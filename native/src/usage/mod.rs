//! Subscription telemetry, kept separate from the token ledger.
pub mod claude;
use crate::{
    cli,
    engine::{Result, now},
    routing::{self, Route, Tier, Window},
};
use chrono::DateTime;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub fn timestamp(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| {
            DateTime::parse_from_rfc3339(v.as_str()?)
                .ok()
                .map(|t| t.timestamp_millis() as f64 / 1000.)
        })
        .filter(|t| (0.0..1e12).contains(t))
}
pub fn window(group: &str, minutes: Option<u32>, left: Option<f64>, reset: &Value) -> Window {
    Window {
        group: group.chars().take(100).collect(),
        minutes,
        left: left.filter(|v| (0.0..=100.).contains(v)),
        reset: timestamp(reset),
    }
}
pub fn agy(v: &Value) -> Vec<Window> {
    let mut out = Vec::new();
    for row in v["command"]["data"]["groups"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let name = row["name"].as_str().unwrap_or_default();
        for b in row["buckets"].as_array().into_iter().flatten() {
            let minutes = match b["window"].as_str() {
                Some("5h") => Some(300),
                Some("weekly") => Some(10080),
                Some("daily") => Some(1440),
                _ => None,
            };
            let group = if minutes.is_some() {
                name.to_owned()
            } else {
                format!("{name} · {}", b["name"].as_str().unwrap_or_default())
            };
            out.push(window(
                &group,
                minutes,
                b["remaining_fraction"].as_f64().map(|n| n * 100.),
                &b["reset_time"],
            ));
        }
    }
    out
}
pub fn codex(v: &Value) -> Vec<Window> {
    let mut out = vec![];
    let mut parse = |key: &str, g: &Value| {
        let label = g["limitName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(key);
        for slot in ["primary", "secondary"] {
            let s = &g[slot];
            if s.is_object() {
                out.push(window(
                    label,
                    s["windowDurationMins"]
                        .as_u64()
                        .and_then(|m| m.try_into().ok()),
                    s["usedPercent"].as_f64().map(|v| 100. - v),
                    &s["resetsAt"],
                ));
            }
        }
    };
    if let Some(by_id) = v["rateLimitsByLimitId"]
        .as_object()
        .filter(|m| !m.is_empty())
    {
        for (id, group) in by_id {
            parse(id, group);
        }
    } else {
        parse("codex", &v["rateLimits"]);
    }
    out
}

fn query_codex(cancel: &AtomicBool) -> Result<Vec<Window>> {
    let mut child = cli::command("codex")?
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(16);
    thread::spawn(move || {
        for line in BufReader::new(output)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if let Ok(msg) = serde_json::from_str::<Value>(&line)
                && msg.get("id").is_some()
                && tx.send(msg).is_err()
            {
                break;
            }
        }
    });
    let result = (|| -> Result<Vec<Window>> {
        writeln!(
            input,
            "{}",
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"neural","version":env!("CARGO_PKG_VERSION")}}})
        )?;
        let start = Instant::now();
        let mut initialized = false;
        while start.elapsed() < Duration::from_secs(12) && !cancel.load(Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(v) if v["id"] == 1 && !initialized => {
                    if !v["error"].is_null() {
                        break;
                    }
                    initialized = true;
                    writeln!(input, "{}", json!({"method":"initialized"}))?;
                    writeln!(
                        input,
                        "{}",
                        json!({"id":2,"method":"account/rateLimits/read","params":{}})
                    )?;
                }
                Ok(v) if v["id"] == 2 && initialized => return Ok(codex(&v["result"])),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
        }
        Err("Codex não respondeu à consulta de saldo".into())
    })();
    drop(input);
    drop(rx);
    let end = Instant::now();
    while !matches!(child.try_wait(), Ok(Some(_))) {
        if end.elapsed() >= Duration::from_secs(2) {
            cli::terminate(&mut child);
            break;
        }
        thread::sleep(Duration::from_millis(30));
    }
    result
}

pub fn read(provider: &str, cancel: &AtomicBool) -> Result<Sample> {
    let windows = match provider {
        "gemini" => {
            let mut cmd = cli::command("agy")?;
            cmd.args(["usage", "--json"]);
            let out = cli::run(cmd, vec![], Duration::from_secs(12), cancel)?;
            if !out.success {
                return Err("Agy indisponível".into());
            }
            agy(&serde_json::from_str(&out.stdout)?)
        }
        "chatgpt" => query_codex(cancel)?,
        "claude" => return claude::refresh(cancel),
        _ => return Err("Provedor desconhecido".into()),
    };
    if windows.is_empty() {
        return Err("Sem dados do plano".into());
    }
    Ok(Sample {
        windows,
        checked: now(),
    })
}

#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Sample {
    pub checked: f64,
    pub windows: Vec<Window>,
}
#[derive(Default, Clone)]
pub struct Book {
    pub readings: HashMap<String, Sample>,
    streamed: Vec<(f64, Window)>,
}
impl Book {
    pub fn merge(&mut self, name: &str, sample: Sample) {
        if !sample.windows.is_empty()
            && self
                .readings
                .get(name)
                .is_none_or(|s| s.checked < sample.checked)
        {
            self.readings.insert(name.into(), sample);
        }
    }
    pub fn observe(&mut self, event: &Value, ts: f64) {
        if event["type"] != "plan_usage" || event["warrior"] != "claude" {
            return;
        }
        let Ok(w) = serde_json::from_value::<Window>(event["window"].clone()) else {
            return;
        };
        if let Some(old) = self
            .streamed
            .iter_mut()
            .find(|(_, v)| v.minutes == w.minutes && v.group == w.group)
        {
            if ts > old.0 && (w.left.is_some() || old.1.reset != w.reset) {
                *old = (ts, w);
            }
        } else {
            self.streamed.push((ts, w));
        }
    }
    pub fn rows(&self, name: &str) -> Vec<(f64, Window)> {
        let mut out: Vec<_> = self
            .readings
            .get(name)
            .into_iter()
            .flat_map(|s| s.windows.iter().cloned().map(|w| (s.checked, w)))
            .collect();
        if name == "claude" {
            for (time, w) in &self.streamed {
                if let Some(old) = out
                    .iter_mut()
                    .find(|(_, v)| v.minutes == w.minutes && v.group == w.group)
                {
                    if *time > old.0 && (w.left.is_some() || old.1.reset != w.reset) {
                        *old = (*time, w.clone());
                    }
                } else {
                    out.push((*time, w.clone()));
                }
            }
        }
        out
    }
    pub fn apply(&self, cfg: &Value, tiers: &mut [Tier; 3], at: f64) {
        for (i, tier) in tiers.iter_mut().enumerate() {
            let name = cfg["tiers"][i]["warrior"].as_str().unwrap_or_default();
            let exe = cfg["warriors"][name]["cmd"][0].as_str().unwrap_or_default();
            tier.capacity = self
                .rows(name)
                .into_iter()
                .filter_map(|(checked, w)| routing::capacity(name, exe, checked, at, &[w]))
                .min_by(|a, b| a.margin.total_cmp(&b.margin));
        }
    }
}
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum State {
    Priority,
    Available,
    Preserve,
    Paused,
    Empty,
    Unknown,
}
pub struct Preview {
    pub tiers: [Tier; 3],
    pub routes: [Option<Route>; 3],
    pub states: [State; 3],
}
impl Preview {
    pub fn new(tiers: [Tier; 3], at: f64) -> Self {
        let routes = std::array::from_fn(|i| routing::route(1 + i as u8 * 3, at, &tiers));
        let states = std::array::from_fn(|i| {
            let t = tiers[i];
            let own = (i * 3 + 1) as u8;
            if t.paused_until > at {
                return State::Paused;
            }
            let Some(cap) = t.capacity else {
                return State::Unknown;
            };
            if cap.left == 0. {
                State::Empty
            } else if routes[0].as_ref().is_some_and(|r| r.level == own) {
                State::Priority
            } else if cap.margin < 0. || routes[i].as_ref().is_none_or(|r| r.level != own) {
                State::Preserve
            } else {
                State::Available
            }
        });
        Self {
            tiers,
            routes,
            states,
        }
    }
}
