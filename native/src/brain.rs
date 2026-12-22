//! Replay one root task, preserving separate branches and every attempt.
use serde_json::Value;

#[derive(Default, Debug)]
pub struct Attempt {
    pub node: usize,
    pub run: String,
    pub part: Option<usize>,
    pub number: u64,
    pub state: String,
    pub tokens: Option<u64>,
    pub cached: u64,
    pub ms: Option<u64>,
    pub tool: String,
    pub target: String,
    pub verified: Option<bool>,
    pub from: Vec<usize>,
    pub error: String,
    pub role: String,
}
#[derive(Default, Debug)]
pub struct Graph {
    pub task: String,
    pub run: String,
    pub steps: Vec<Attempt>,
    pub edges: Vec<(usize, usize)>,
    pub status: String,
    pub changed: Vec<String>,
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
impl Graph {
    pub fn latest(&self, node: usize) -> Option<&Attempt> {
        self.steps.iter().rev().find(|a| a.node == node)
    }
    pub fn replay(events: &[Value]) -> Self {
        let Some(root) = events
            .iter()
            .rev()
            .find(|e| matches!(text(e, "type"), "task" | "plan_start") && e["parent"].is_null())
        else {
            return Self::default();
        };
        let id = text(root, "run");
        let mut graph = Self {
            run: id.into(),
            task: text(root, "task").into(),
            status: "run".into(),
            ..Default::default()
        };
        graph.steps.push(Attempt {
            node: 0,
            run: id.into(),
            state: "run".into(),
            ..Default::default()
        });
        let mut owners = std::collections::HashMap::from([(id, None)]);
        let mut deps = &Value::Null;
        for e in events {
            let run = text(e, "run");
            let kind = text(e, "type");
            if kind == "task" && text(e, "parent") == id {
                owners.insert(run, e["part"].as_u64().map(|n| n as usize));
            }
            let Some(&part) = owners.get(run) else {
                continue;
            };
            let number = e["attempt"].as_u64();
            match kind {
                "classified" | "planned" => {
                    let orch = &mut graph.steps[0];
                    orch.state = "ok".into();
                    orch.tokens = e["tokens"].as_u64();
                    orch.ms = e["ms"].as_u64();
                    if kind == "planned" {
                        deps = &e["deps"];
                    }
                }
                "dispatch" => {
                    let Some(node) = e["level"].as_u64().filter(|n| (1..=9).contains(n)) else {
                        continue;
                    };
                    graph.steps[0].state = "ok".into();
                    graph.steps.push(Attempt {
                        node: node as usize,
                        run: run.into(),
                        part,
                        number: number.unwrap_or(1),
                        role: text(e, "role").into(),
                        state: "run".into(),
                        ..Default::default()
                    });
                }
                "result" | "action" | "verify" => {
                    let Some(step) = graph.steps.iter_mut().rev().find(|a| {
                        a.node != 0 && a.run == run && number.is_none_or(|n| a.number == n)
                    }) else {
                        continue;
                    };
                    match kind {
                        "action" => {
                            step.tool = text(e, "tool").into();
                            step.target = text(e, "target").into();
                        }
                        "verify" => step.verified = e["ok"].as_bool(),
                        _ => {
                            step.state = text(e, "status").into();
                            step.tokens = e["tokens"].as_u64();
                            step.cached = e["cache_tokens"].as_u64().unwrap_or(0);
                            step.ms = e["ms"].as_u64();
                            step.error = text(e, "error").into();
                        }
                    }
                }
                "run_end" | "plan_end" => {
                    let status = text(e, "status");
                    if run == id {
                        graph.status = status.into();
                    }
                    for step in &mut graph.steps {
                        if step.run == run && step.state == "run" {
                            step.state = status.into();
                        }
                    }
                }
                "changes" => {
                    if !graph.changed.iter().any(|r| r == run) {
                        graph.changed.push(run.into());
                    }
                }
                "undone" => graph.changed.retain(|r| r != run),
                _ => {}
            }
        }
        let mut previous = std::collections::HashMap::<String, usize>::new();
        for i in 1..graph.steps.len() {
            let step = &graph.steps[i];
            let mut sources = vec![];
            if let Some(j) = previous.insert(step.run.clone(), i) {
                sources.push(j);
            } else if let Some(list) = step
                .part
                .and_then(|part| deps.get(part))
                .and_then(Value::as_array)
                .filter(|v| !v.is_empty())
            {
                for part in list.iter().filter_map(Value::as_u64) {
                    if let Some(j) = graph
                        .steps
                        .iter()
                        .rposition(|a| a.part == Some(part as usize))
                    {
                        sources.push(j);
                    }
                }
            } else {
                sources.push(0);
            }
            for &j in &sources {
                if graph.steps[j].node != step.node {
                    graph.edges.push((j, i));
                } else if let Some((_, last)) =
                    graph.edges.iter_mut().rev().find(|(_, end)| *end == j)
                {
                    *last = i;
                }
            }
            graph.steps[i].from = sources;
        }
        graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn dependencies_and_repeated_levels() {
        let graph = Graph::replay(&[
            json!({"type":"plan_start","run":"p","task":"example"}),
            json!({"type":"planned","run":"p","deps":[[],[],[0,1]]}),
            json!({"type":"task","run":"a","parent":"p","part":0}),
            json!({"type":"task","run":"b","parent":"p","part":1}),
            json!({"type":"task","run":"c","parent":"p","part":2}),
            json!({"type":"dispatch","run":"a","level":2}),
            json!({"type":"dispatch","run":"b","level":6,"attempt":1}),
            json!({"type":"result","run":"b","level":6,"attempt":1,"status":"escalate","tokens":200}),
            json!({"type":"dispatch","run":"b","level":6,"attempt":2}),
            json!({"type":"verify","run":"b","attempt":2,"ok":true}),
            json!({"type":"dispatch","run":"c","level":8}),
            json!({"type":"run_end","run":"c","status":"cancelled"}),
        ]);
        assert_eq!(graph.edges, [(0, 1), (0, 3), (1, 4), (3, 4)]);
        assert_eq!(graph.steps[2].tokens, Some(200));
        assert_eq!(graph.latest(6).unwrap().verified, Some(true));
        assert_eq!(graph.latest(8).unwrap().state, "cancelled");
    }
    #[test]
    fn only_latest_task_is_displayed() {
        let graph = Graph::replay(&[
            json!({"type":"task","run":"old"}),
            json!({"type":"dispatch","run":"old","level":9}),
            json!({"type":"task","run":"new","follows":"old"}),
            json!({"type":"dispatch","run":"new","level":2}),
            json!({"type":"action","run":"new","tool":"Read","target":"main.rs"}),
            json!({"type":"dispatch","run":"new","level":10}),
        ]);
        assert_eq!(graph.edges, [(0, 1)]);
        assert!(graph.latest(9).is_none());
        assert_eq!(graph.latest(2).unwrap().target, "main.rs");
    }
}
