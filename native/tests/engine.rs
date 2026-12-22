use neural::{
    cli,
    engine::{Engine, Request},
    store::Store,
};
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

fn setup(replies: [&str; 3]) -> (tempfile::TempDir, Engine, Request) {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("projeto com espaços");
    std::fs::create_dir(&folder).unwrap();
    let mut cfg = cli::defaults();
    let script = std::path::absolute("../tests/fake_cli.py").unwrap();
    for (name, reply) in ["gemini", "chatgpt", "claude"].into_iter().zip(replies) {
        cfg["warriors"][name] = json!({"cmd":["python",script,name,reply,"reply:{\"level\": 2}"]});
    }
    // The classifier runs with the same read-only checks as a real CLI.
    let shim = temp.path().join("fixture.cmd");
    std::fs::write(
        &shim,
        r#"@echo off
if "%~1"=="--version" (echo 1.2.3 & exit /b 0)
if "%~1"=="--help" (echo --mode plan accept-edits & exit /b 0)
python %*
"#,
    )
    .unwrap();
    let agy = &mut cfg["warriors"]["gemini"];
    agy["cmd"][0] = json!(shim);
    agy["version"] = json!(["agy", "--version"]);
    agy["permissions"] = json!({"plan":["--mode","plan"],"edits":["--mode","accept-edits"]});
    let engine = Engine::new(temp.path().join("profile"), cfg);
    let req = Request {
        task: "Crie um site".into(),
        folder,
        permission: "edits".into(),
        level: None,
        ..Default::default()
    };
    (temp, engine, req)
}
fn execute(engine: &Engine, req: &Request) -> Vec<Value> {
    let mut events = Vec::new();
    engine
        .execute(req, &AtomicBool::new(false), |e| events.push(e))
        .unwrap();
    assert!(engine.tiers.lock().unwrap().iter().all(|t| t.active == 0));
    events
}
#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn handoff_and_history() {
    let (_dir, engine, req) = setup([
        "reply:ESCALAR: 6 difícil",
        "reply:ESCALAR: 9 precisa revisão",
        "reply:feito",
    ]);
    let events = execute(&engine, &req);
    let levels: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "dispatch")
        .map(|e| e["level"].as_u64().unwrap())
        .collect();
    assert_eq!(levels, [2, 6, 9], "{events:?}");
    assert_eq!(events.last().unwrap()["answer"], "feito");
    let saved = Store::readonly(&engine.home.join("neural.db"))
        .unwrap()
        .events(0, 100)
        .unwrap();
    assert_eq!(
        events,
        saved.into_iter().map(|(_, e)| e).collect::<Vec<_>>()
    );
}
#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn quota_and_block() {
    let (_dir, engine, mut req) =
        setup(["fail:429", "reply:BLOQUEADO: Qual pasta?", "reply:errado"]);
    req.task = "Liste os arquivos".into();
    let events = execute(&engine, &req);
    let last = events.last().unwrap();
    assert_eq!(last["status"], "blocked", "{events:?}");
    assert_eq!(last["answer"], "Qual pasta?");
    assert_eq!(last["attempts"], 2);
    let events = execute(&engine, &req);
    assert_eq!(
        events.iter().find(|e| e["type"] == "dispatch").unwrap()["routing"]["reason"],
        "quota"
    );
}
#[test]
#[ignore = "uses Python to echo the prompt"]
fn only_agy_is_told_that_commands_are_denied() {
    let (_dir, engine, mut req) = setup(["", "", ""]);
    let mut cfg = (*engine.config).clone();
    for name in ["gemini", "chatgpt", "claude"] {
        cfg["warriors"][name] = json!({"cmd":["python","-c","import sys;sys.stdout.buffer.write(sys.stdin.buffer.read())"]});
    }
    let engine = engine.with_config(cfg);
    for (level, permission, told) in [
        (1, "edits", true),
        (1, "auto", true),
        (1, "bypass", false),
        (4, "edits", false),
        (7, "edits", false),
    ] {
        req.level = Some(level);
        req.permission = permission.into();
        let events = execute(&engine, &req);
        let prompt = events.last().unwrap()["answer"].as_str().unwrap();
        assert!(prompt.ends_with(&req.task), "{events:?}");
        assert_eq!(
            prompt.contains("não pode executar comandos"),
            told,
            "{level} {permission}"
        );
    }
}
#[test]
#[ignore = "uses a Python subprocess as a streaming test double"]
fn live_before_exit_and_cancellation() {
    let temp = tempfile::tempdir().unwrap();
    let mut cmd = cli::command("python").unwrap();
    cmd.current_dir(temp.path()).args([
        "-u",
        "-c",
        "import time; print('streaming'); time.sleep(30)",
    ]);
    let cancel = AtomicBool::new(false);
    let result = cli::stream(cmd, Vec::new(), Duration::from_secs(5), &cancel, |line| {
        assert_eq!(line, "streaming");
        cancel.store(true, Ordering::Relaxed);
    });
    assert!(matches!(result,Err(e) if e.kind()==std::io::ErrorKind::Interrupted));
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn native_edit_can_be_reviewed_and_undone() {
    use neural::review::{Revision, Shadow};
    let (_dir, engine, mut req) = setup(["reply:ok", "reply:ok", "reply:ok"]);
    req.level = Some(4);
    req.task = "@write demo.txt novo".into();
    let file = req.folder.join("demo.txt");
    std::fs::write(&file, "original").unwrap();
    let events = execute(&engine, &req);
    let change = events
        .iter()
        .find(|e| e["type"] == "changes")
        .expect("changes");
    let rev: Revision = serde_json::from_value(change.clone()).unwrap();
    let shadow = Shadow::new(&engine.home, &req.folder).unwrap();
    assert!(shadow.diff(&rev, 0, 1).unwrap().contains("+novo"));
    let mut db = Store::open(&engine.home).unwrap();
    shadow
        .undo(&mut db, change["run"].as_str().unwrap(), &rev.after)
        .unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "original");
}
