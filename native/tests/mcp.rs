use neural::{
    cli,
    engine::Result,
    mcp::{self, Catalog, Entry, Session},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::Stdio,
};

#[test]
fn native_demo_and_all_three_adapters() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("data");
    let root = tmp.path();
    let mut entry = Entry::demo()?;
    assert_eq!(mcp::probe(&entry, root)?, ["neural_ping"]);
    entry.providers = vec!["gemini".into(), "chatgpt".into(), "claude".into()];
    mcp::update(&home, root, &entry, false)?;
    for provider in &entry.providers {
        let plan = Session::start(&home, root, root, provider, "plan")?;
        assert!(plan.args.is_empty() && !root.join(".agents").exists());
        let active = Session::start(&home, root, root, provider, "edits")?;
        let flags = active.args.join(" ");
        assert!(flags.contains("neural_ping"));
        assert_eq!(
            mcp::activity(root, &entry.name),
            [(provider.clone(), false)]
        );
        match provider.as_str() {
            "gemini" => assert!(root.join(".agents/mcp_config.json").exists()),
            "chatgpt" => assert!(flags.contains(".tools.neural_ping.approval_mode=\"approve\"")),
            _ => {
                let data: Value = serde_json::from_str(&active.args[1])?;
                let spec = &data["mcpServers"]["neural_neural_demo"];
                let mut proc = cli::command(spec["command"].as_str().unwrap())?
                    .args(neural::invoke::strings(&spec["args"])?)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                let mut tx = proc.stdin.take().unwrap();
                let mut rx = BufReader::new(proc.stdout.take().unwrap());
                writeln!(
                    tx,
                    "{}",
                    json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})
                )?;
                let mut line = String::new();
                rx.read_line(&mut line)?;
                assert!(line.contains("serverInfo"));
                assert_eq!(mcp::activity(root, &entry.name), [(provider.clone(), true)]);
                writeln!(
                    tx,
                    "{}",
                    json!({"id":2,"method":"tools/call","params":{"name":"neural_ping"}})
                )?;
                line.clear();
                rx.read_line(&mut line)?;
                assert!(line.contains("NEURAL_PONG"));
                drop(tx);
                assert!(proc.wait()?.success());
                assert!(
                    !Path::new(spec["args"][1].as_str().unwrap())
                        .with_extension("ready")
                        .exists()
                );
            }
        }
        drop(active);
        assert!(mcp::activity(root, &entry.name).is_empty() && !root.join(".agents").exists());
    }
    Ok(())
}

#[test]
fn workspace_preserves_edits_and_rejects_collisions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut entry = Entry::demo()?;
    entry.providers.push("gemini".into());
    mcp::update(root, root, &entry, false)?;
    fs::create_dir(root.join(".agents"))?;
    let config = root.join(".agents/mcp_config.json");
    let original = r#"{ "mcpServers": {"other":{}} }"#;
    fs::write(&config, original)?;
    let open = || Session::start(root, root, root, "gemini", "edits");
    let active = open()?;
    assert!(open().is_err());
    drop(active);
    assert_eq!(fs::read_to_string(&config)?, original);
    let active = open()?;
    fs::write(&config, "{}")?;
    drop(active);
    assert_eq!(fs::read_to_string(&config)?, "{}");
    Ok(())
}

#[test]
fn discovery_grants_are_scoped_and_suspend_on_change() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    let profile = tmp.path().join("profile");
    fs::create_dir_all(project.join(".codex"))?;
    fs::create_dir_all(project.join(".agents"))?;
    let file = project.join(".codex/config.toml");
    fs::write(
        &file,
        "[mcp_servers.local]\ncommand='sample'\n[mcp_servers.local.env]\nVALUE='private-value'",
    )?;
    fs::write(
        project.join(".mcp.json"),
        json!({"mcpServers":{"local":{"command":"sample","disabled":true}}}).to_string(),
    )?;
    fs::write(
        project.join(".agents/mcp_config.json"),
        json!({"mcpServers":{"local":{"serverUrl":"http://localhost:3845/mcp"}}}).to_string(),
    )?;
    let scan = Catalog::scan(&project, tmp.path(), None, None);
    assert_eq!(scan.entries.len(), 3);
    assert!(!serde_json::to_string(&scan.entries)?.contains("private-value"));
    assert_eq!(
        scan.entries.values().filter(|e| scan.supported(e)).count(),
        2
    );
    let mut chosen = scan
        .entries
        .values()
        .find(|e| e.origin == "Codex")
        .unwrap()
        .clone();
    chosen.providers.push("claude".into());
    mcp::update(&profile, &project, &chosen, false)?;
    assert!(mcp::list(&profile, tmp.path())?.is_empty());
    assert!(!fs::read_to_string(profile.join("mcp-projects.json"))?.contains("private-value"));
    let open = || Session::start(&profile, &project, &project, "claude", "edits");
    let flags = open()?.args.join(" ");
    assert!(flags.contains("--mcp-config") && !flags.contains("private-value"));
    fs::write(file, "[mcp_servers.local]\ncommand='changed'")?;
    assert!(open()?.args.is_empty());
    assert!(mcp::update(&profile, &project, &chosen, false).is_err());
    mcp::update(&profile, &project, &chosen, true)?;
    assert!(mcp::list(&profile, &project)?.is_empty());
    Ok(())
}

#[test]
fn invalid_grants_and_urls_are_rejected() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for url in [
        "http://example.org",
        "https://user:pass@example.org",
        "file:///test",
        "https://example.org/?secret=123",
    ] {
        let row = Entry {
            name: "test".into(),
            url: url.into(),
            ..Default::default()
        };
        assert!(mcp::update(root, root, &row, false).is_err());
    }
    let mut entry = Entry::demo()?;
    entry.tools = vec!["*".into()];
    assert!(mcp::update(root, root, &entry, false).is_err());
    Ok(())
}

#[test]
fn streamable_http_keeps_session_and_handles_events() -> Result<()> {
    let server = std::net::TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/mcp", server.local_addr()?);
    let worker = std::thread::spawn(move || -> Result<()> {
        for phase in 0..3 {
            let (mut socket, _) = server.accept()?;
            let mut reader = BufReader::new(&socket);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line)?;
                if line.trim().is_empty() {
                    break;
                }
                headers.push_str(&line.to_lowercase());
            }
            let len = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()?;
            let mut bytes = vec![0; len];
            reader.read_exact(&mut bytes)?;
            let body: Value = serde_json::from_slice(&bytes)?;
            assert_eq!(
                body["method"],
                ["initialize", "notifications/initialized", "tools/list"][phase]
            );
            if phase > 0 {
                assert!(
                    headers.contains("mcp-session-id: trial")
                        && headers.contains("mcp-protocol-version: 2025-06-18")
                );
            }
            let (kind, payload) = match phase {
                0 => (
                    "application/json",
                    json!({"id":1,"result":{"protocolVersion":"2025-06-18"}}).to_string(),
                ),
                1 => ("application/json", String::new()),
                _ => (
                    "text/event-stream",
                    format!(
                        ": event\n\ndata: {}\n\n",
                        json!({"id":2,"result":{"tools":[{"name":"trial"}]}})
                    ),
                ),
            };
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nMcp-Session-Id: trial\r\nConnection: close\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{payload}",
                payload.len()
            )?;
        }
        Ok(())
    });
    let entry = Entry {
        name: "http".into(),
        url,
        ..Default::default()
    };
    assert_eq!(mcp::probe(&entry, Path::new("."))?, ["trial"]);
    worker.join().unwrap()?;
    Ok(())
}
