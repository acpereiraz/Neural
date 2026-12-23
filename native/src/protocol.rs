//! Provider wire formats. Raw tool payloads stay inside this module.
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident,$s:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
    };
}
pattern!(
    SESSION,
    r#"(?:"(?:conversation|session|thread)_id"\s*:\s*"|session id:\s*)([\w-]{8,})"#
);
pattern!(
    SECRET,
    r#"(?i)((?:token|password|secret|api[_-]?key|bearer)["']?[\s=:]+["']?)[^\s"',}]+"#
);
pattern!(SHELL, r#"(?i)^"?[^"]*powershell(?:\.exe)?"?\s+-Command\s+"#);
pattern!(USAGE, r"tokens used(?:\x1b\[[\d;]*m)?\s+([\d.,]+)");
pattern!(BLOCKED, r"(?i)^\W*BLOQUEADO:");
pattern!(ESCALATE, r"(?i)^\W*ESCALAR:(?:\s*([1-9])\b)?");
pattern!(LEVEL, r#""level"\s*:\s*"?(\d+)"#);
pattern!(
    QUOTA,
    r"(?i)usage limit|rate.?limit (?:reached|exceeded|hit)|too many requests|\b429\b|RESOURCE_EXHAUSTED|quota (?:exceeded|exhausted|reached)|exceeded your (?:current )?quota|credit balance"
);
pattern!(
    AUTH,
    r"(?i)auth method|not logged in|log ?in again|/login\b|\b401\b.{0,40}unauthori[sz]ed|unauthori[sz]ed.{0,40}\b401\b"
);

pub fn redact(text: &str) -> String {
    SECRET.replace_all(text, "$1***").into_owned()
}
pub fn tail(text: &str, n: usize) -> &str {
    text.char_indices()
        .rev()
        .nth(n.saturating_sub(1))
        .map_or(text, |(i, _)| &text[i..])
}
/// The question of a blocked agent, without its marker.
pub fn question(text: &str) -> String {
    tail(BLOCKED.replace(text, "").trim(), 2000).into()
}
pub fn level(text: &str) -> Option<u8> {
    LEVEL.captures(text)?[1]
        .parse()
        .ok()
        .filter(|v| (1..=9).contains(v))
}
pub fn requested(text: &str) -> Option<u8> {
    ESCALATE.captures(text)?.get(1)?.as_str().parse().ok()
}
fn status(ok: bool, text: &str, err: &str) -> &'static str {
    if ok {
        if BLOCKED.is_match(text) {
            "blocked"
        } else if text.is_empty() || ESCALATE.is_match(text) {
            "escalate"
        } else {
            "ok"
        }
    } else {
        let msg = format!("{}\n{}", tail(text, 600), tail(err, 1500));
        if QUOTA.is_match(&msg) {
            "quota"
        } else if AUTH.is_match(&msg) {
            "auth"
        } else {
            "error"
        }
    }
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn basename(s: &str) -> &str {
    s.rsplit(['\\', '/']).next().unwrap_or_default()
}
fn short(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 90 {
        format!("{}…", s.chars().take(89).collect::<String>())
    } else {
        s
    }
}

pub fn live(line: &str, mut emit: impl FnMut(Value)) {
    let Ok(e) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let mut action = |tool: &str, target: &str| {
        let text: String = redact(target).chars().take(4096).collect();
        emit(json!({"type":"action","tool":tool,"target":text}));
    };
    let su = &e["step_update"];
    let item = &e["item"];
    if su["step_type"] == "tool" && su["state"] == "ACTIVE" {
        let p = &su["tool_info"]["parameters"];
        let name = su["tool_name"].as_str().unwrap_or("tool");
        let t = ["CommandLine", "command", "Path", "path"]
            .iter()
            .find_map(|k| p[*k].as_str())
            .or_else(|| p.as_object()?.values().find_map(Value::as_str))
            .unwrap_or_default();
        if name == "run_command" {
            action(name, t)
        } else if t.starts_with('/') || t.contains(":\\") {
            action(name, basename(t))
        } else {
            action(name, &short(t))
        }
    } else if e["type"] == "assistant" {
        for c in e["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["type"] == "tool_use")
        {
            let p = &c["input"];
            let tool = c["name"].as_str().unwrap_or("tool");
            if let Some(file) = p["file_path"].as_str() {
                action(tool, basename(file));
            } else if let Some(cmd) = p["command"].as_str() {
                action(tool, cmd);
            } else {
                action(
                    tool,
                    &short(p["pattern"].as_str().unwrap_or(string(&p["path"]))),
                );
            }
        }
    } else if e["type"] == "rate_limit_event" && e["rate_limit_info"].is_object() {
        let info = &e["rate_limit_info"];
        let (group, minutes) = match string(&info["rateLimitType"]) {
            "five_hour" => ("", Some(300)),
            "seven_day" => ("", Some(10080)),
            v => (v, None),
        };
        let left = info["utilization"]
            .as_f64()
            .filter(|u| (0.0..=1.0).contains(u))
            .map(|u| (1. - u) * 100.);
        emit(
            json!({"type":"plan_usage","window":{"group":group,"minutes":minutes,"left":left,"reset":info["resetsAt"].as_f64()}}),
        );
    } else {
        let kind = string(&e["type"]);
        match (kind, string(&item["type"])) {
            ("item.started" | "item.completed", "mcp_tool_call") => action(
                "mcp",
                &short(&format!(
                    "{}/{} · {}",
                    string(&item["server"]),
                    string(&item["tool"]),
                    item["status"].as_str().unwrap_or(kind)
                )),
            ),
            ("item.started", "command_execution") => action(
                "command",
                SHELL
                    .replace(string(&item["command"]), "")
                    .trim_matches('"'),
            ),
            ("item.completed", "file_change") => action(
                "edit",
                &item["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| basename(string(&x["path"])))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            _ => {}
        }
    }
}

#[derive(Debug)]
pub struct Reply {
    pub text: String,
    pub error: String,
    pub tokens: Option<u64>,
    pub cached: u64,
    pub session: Option<String>,
    pub status: &'static str,
    pub version: Option<String>,
}

pub fn decode(spec: &Value, success: bool, out: &str, err: &str) -> Reply {
    let session = SESSION
        .captures(out)
        .or_else(|| SESSION.captures(err))
        .map(|m| m[1].to_owned());
    let mut tokens = USAGE
        .captures(err)
        .and_then(|m| m[1].replace([',', '.'], "").parse().ok());
    let mut cached = 0;
    let mut error = err.trim().to_owned();
    let mut text = out.trim().to_owned();
    let events: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(Value::is_object)
        .collect();
    let turns: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "turn.completed" && e["usage"].is_object())
        .map(|e| &e["usage"])
        .collect();
    if !turns.is_empty() {
        let total: u64 = turns
            .iter()
            .map(|u| {
                u["input_tokens"].as_u64().unwrap_or(0) + u["output_tokens"].as_u64().unwrap_or(0)
            })
            .sum();
        cached = turns
            .iter()
            .filter_map(|u| u["cached_input_tokens"].as_u64())
            .sum();
        tokens = Some(total.saturating_sub(cached));
        text = events
            .iter()
            .rev()
            .find(|e| e["type"] == "item.completed" && e["item"]["type"] == "agent_message")
            .map(|e| string(&e["item"]["text"]).to_owned())
            .unwrap_or_default();
    } else if let Some(key) = spec["json"].as_str() {
        if let Some(mut data) = events
            .iter()
            .rev()
            .find(|e| e["event"] == "result" || e["type"] == "result")
            .or_else(|| events.first().filter(|_| events.len() == 1))
        {
            if data["event"] == "result" && data["result"].is_object() {
                data = &data["result"];
            }
            let usage = &data["usage"];
            let mut total = 0u64;
            for (k, v) in usage.as_object().into_iter().flatten() {
                let count = v.as_u64().unwrap_or(0);
                if k.ends_with("tokens") {
                    total = total.saturating_add(count);
                }
                if k.contains("token") && (k.contains("cache_read") || k.starts_with("cached")) {
                    cached += count;
                }
            }
            tokens = usage["total_tokens"]
                .as_u64()
                .or(Some(total.saturating_sub(cached)))
                .filter(|n| *n > 0);
            text = string(&data[key]).to_owned();
            if !data["error"].is_null() {
                error.push('\n');
                error.push_str(&data["error"].to_string());
            }
            let denied: Vec<_> = data["denied_actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["display_name"].as_str().or_else(|| v["action"].as_str()))
                .collect();
            // A denied action ends the turn, so the text is only what came before it.
            if !denied.is_empty() && !BLOCKED.is_match(&text) && !ESCALATE.is_match(&text) {
                text = format!(
                    "ESCALAR: o CLI negou permissão para {} (o modo sem terminal não pergunta)\n{text}",
                    denied.join(", ")
                );
            }
        }
    } else {
        for e in &events {
            if matches!(string(&e["type"]), "error" | "turn.failed") {
                text.clear();
                error.push('\n');
                error.push_str(
                    e["message"]
                        .as_str()
                        .unwrap_or(string(&e["error"]["message"])),
                );
            }
        }
    }
    let status = status(success, text.trim(), &error);
    Reply {
        text: text.trim().into(),
        error: redact(error.trim()),
        tokens,
        cached,
        session,
        status,
        version: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_denied_action_is_not_a_finished_task() {
        let reply = |text: &str, denied: Value| {
            let line = json!({"event":"result","result":{"status":"SUCCESS","response":text,"denied_actions":denied}});
            decode(&json!({"json":"response"}), true, &line.to_string(), "")
        };
        let denied = json!([{"action":"command","display_name":"Bash"}]);
        let waiting = reply("I'm waiting for the research subagent.", denied.clone());
        assert_eq!(waiting.status, "escalate");
        assert!(waiting.text.contains("Bash") && waiting.text.contains("subagent"));
        assert_eq!(reply("BLOQUEADO: Qual pasta?", denied).status, "blocked");
        assert_eq!(reply("Pronto", json!([])).status, "ok");
    }
    #[test]
    fn decisions() {
        assert_eq!(status(true, "**BLOQUEADO: acesso", ""), "blocked");
        assert_eq!(status(false, "", "rate limit exceeded"), "quota");
        assert_eq!(status(false, "", "401 unauthorized"), "auth");
        assert_eq!(
            status(false, &format!("quota exceeded {}", "á".repeat(601)), ""),
            "error"
        );
        assert_eq!(requested("ESCALAR: 9 tarefa"), Some(9));
        assert_eq!(level(r#"{"level":"10"}"#), None);
        assert_eq!(
            redact("api_key=abc password: xyz Bearer t"),
            "api_key=*** password: *** Bearer ***"
        );
    }
}
