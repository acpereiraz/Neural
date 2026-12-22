use super::*;
use std::{
    io::{self, BufRead, BufReader, Read},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const VERSION: &str = "2025-06-18";
fn requests() -> [Value; 3] {
    [
        json!({"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":VERSION,"capabilities":{},"clientInfo":{"name":"Neural","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","method":"tools/list","id":2}),
    ]
}
fn response(reader: impl Read, id: &Value, sse: bool) -> Result<Value> {
    for line in BufReader::new(reader.take(1048576)).lines().take(64) {
        let line = line?;
        let data = if sse {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            data
        } else {
            &line
        };
        let value: Value = serde_json::from_str(data)?;
        if value["id"] == *id && value["result"].is_object() {
            return Ok(value["result"].clone());
        }
    }
    Err("Resposta MCP inválida".into())
}
fn http(url: &str) -> Result<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .redirects(0)
        .build();
    let mut session = None::<String>;
    let mut version = None::<String>;
    let mut result = Value::Null;
    for msg in requests() {
        let mut req = agent
            .post(url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        if let Some(id) = &session {
            req = req.set("Mcp-Session-Id", id);
        }
        if let Some(v) = &version {
            req = req.set("MCP-Protocol-Version", v);
        }
        let reply = req.send_string(&msg.to_string())?;
        if !(200..300).contains(&reply.status()) {
            return Err("Falha HTTP".into());
        }
        if msg.get("id").is_none() {
            continue;
        }
        if let Some(s) = reply.header("Mcp-Session-Id") {
            session = Some(s.into());
        }
        result = if reply.content_type() == "text/event-stream" {
            response(reply.into_reader(), &msg["id"], true)?
        } else {
            let data: Value = serde_json::from_reader(reply.into_reader().take(1048576))?;
            if data["id"] != msg["id"] || !data["result"].is_object() {
                return Err("Falha MCP".into());
            }
            data["result"].clone()
        };
        version = Some(result["protocolVersion"].as_str().unwrap_or(VERSION).into());
    }
    Ok(result)
}
fn command(spec: &Spec, cwd: &Path) -> Result<Command> {
    let path = Path::new(&spec.entry.command);
    let exe = if path.is_relative() && path.components().count() > 1 {
        dunce::canonicalize(cwd.join(path))?
    } else {
        path.to_owned()
    };
    let mut cmd = cli::command(exe.to_str().ok_or("Executável inválido")?)?;
    cmd.args(&spec.entry.args).current_dir(cwd).envs(&spec.env);
    Ok(cmd)
}
fn stdio(spec: &Spec, cwd: &Path) -> Result<Value> {
    let mut child = command(spec, cwd)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut run = || -> Result<Value> {
            let mut result = Value::Null;
            for msg in requests() {
                writeln!(input, "{msg}")?;
                input.flush()?;
                if let Some(id) = msg.get("id") {
                    let mut matched = false;
                    for _ in 0..64 {
                        let mut line = String::new();
                        if output.by_ref().take(1048576).read_line(&mut line)? == 0 {
                            break;
                        }
                        let reply: Value = serde_json::from_str(&line)?;
                        if reply["id"] == *id && reply["result"].is_object() {
                            matched = true;
                            result = reply["result"].clone();
                            break;
                        }
                    }
                    if !matched {
                        return Err("Resposta MCP inválida".into());
                    }
                }
            }
            Ok(result)
        };
        let _ = tx.send(run());
    });
    let result = rx.recv_timeout(Duration::from_secs(10));
    if !matches!(child.try_wait(), Ok(Some(_))) {
        cli::terminate(&mut child);
    }
    if result.is_ok() {
        let _ = handle.join();
    }
    result?
}
pub fn probe(row: &Entry, project: &Path) -> Result<Vec<String>> {
    let catalog = if row.source.is_empty() {
        Catalog::default()
    } else {
        Catalog::discover(project)
    };
    let spec = row.resolve(&catalog)?;
    let data = if spec.entry.url.is_empty() {
        stdio(&spec, project)?
    } else {
        http(&spec.entry.url)?
    };
    data["tools"]
        .as_array()
        .ok_or("Sem ferramentas")?
        .iter()
        .take(200)
        .map(|t| {
            t["name"]
                .as_str()
                .map(|s| s.chars().take(128).collect())
                .ok_or_else(|| "Ferramenta inválida".into())
        })
        .collect()
}
pub fn demo() -> Result<()> {
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let m: Value = serde_json::from_str(&line?)?;
        let Some(id) = m.get("id") else { continue };
        let mut reply = json!({"jsonrpc":"2.0","id":id});
        match m["method"].as_str().unwrap_or_default() {
            "initialize" => {
                reply["result"] = json!({"protocolVersion":m["params"]["protocolVersion"],"serverInfo":{"name":"neural-demo","version":"1.0"},"capabilities":{"tools":{}}})
            }
            "tools/list" => {
                reply["result"] = json!({"tools":[{"name":"neural_ping","description":"Return NEURAL_PONG","inputSchema":{"type":"object","properties":{}}}]})
            }
            "tools/call" if m["params"]["name"] == "neural_ping" => {
                reply["result"] = json!({"content":[{"type":"text","text":"NEURAL_PONG"}]})
            }
            "ping" => reply["result"] = json!({}),
            _ => reply["error"] = json!({"code":-32601,"message":"Method not found"}),
        }
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
pub fn relay(path: &Path) -> Result<()> {
    let raw: Value = serde_json::from_slice(&fs::read(path)?)?;
    let spec = Spec {
        entry: serde_json::from_value(raw.clone())?,
        env: serde_json::from_value(raw["env"].clone())?,
    };
    let marker = path.with_extension("ready");
    let mut child = command(&spec, &std::env::current_dir()?)?
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .spawn()?;
    let reader = BufReader::new(child.stdout.take().unwrap());
    let result = (|| -> Result<()> {
        let mut out = io::stdout().lock();
        for line in reader.lines() {
            let line = line?;
            if line.contains("serverInfo")
                && serde_json::from_str::<Value>(&line)
                    .is_ok_and(|m| m["result"]["serverInfo"].is_object())
            {
                fs::write(&marker, [])?;
            }
            writeln!(out, "{line}")?;
            out.flush()?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(marker);
    let start = Instant::now();
    while matches!(child.try_wait(), Ok(None)) && start.elapsed() < Duration::from_millis(250) {
        thread::sleep(Duration::from_millis(10));
    }
    if !matches!(child.try_wait(), Ok(Some(_))) {
        cli::terminate(&mut child);
    }
    result
}
