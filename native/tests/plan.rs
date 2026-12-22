use neural::{
    cli,
    engine::{Engine, Mode, Request, now},
    plan,
    review::Shadow,
    runner::Runner,
    stats,
    store::Store,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

struct Fixture {
    temp: tempfile::TempDir,
    folder: PathBuf,
    cfg: Value,
}
const OK: &str = "reply:feito";
impl Fixture {
    /// `orchestrator` is what the read-only calls answer.
    fn new(replies: [&str; 3], orchestrator: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("projeto com espaços");
        std::fs::create_dir(&folder).unwrap();
        let folder = dunce::canonicalize(folder).unwrap();
        // A small launcher keeps JSON out of the batch file's argument parser.
        let answer = temp.path().join("orchestrator.txt");
        std::fs::write(&answer, orchestrator).unwrap();
        let launcher = temp.path().join("launcher.py");
        std::fs::write(
            &launcher,
            format!(
                "import runpy,sys\nsys.argv[3:3]=[open({:?},encoding='utf-8').read()]\nrunpy.run_path({:?},run_name='__main__')\n",
                answer,
                std::path::absolute("../tests/fake_cli.py").unwrap()
            ),
        )
        .unwrap();
        let shim = temp.path().join("fixture.cmd");
        std::fs::write(&shim, "@echo off\r\nif \"%~1\"==\"--version\" (echo 1.2.3& exit /b 0)\r\nif \"%~1\"==\"--help\" (echo --mode plan accept-edits& exit /b 0)\r\npython %*\r\n").unwrap();
        let mut cfg = cli::defaults();
        for (name, reply) in ["gemini", "chatgpt", "claude"].into_iter().zip(replies) {
            cfg["warriors"][name] = json!({"cmd":[shim,launcher,name,reply],"version":[name,"--version"],"permissions":{"plan":["--mode","plan"],"edits":["--mode","accept-edits"]}});
        }
        Self { temp, folder, cfg }
    }
    fn home(&self) -> PathBuf {
        self.temp.path().join("profile")
    }
    fn engine(&self) -> Engine {
        Engine::new(self.home(), self.cfg.clone())
    }
    fn request(&self, task: &str, mode: Mode) -> Request {
        Request {
            task: task.into(),
            folder: self.folder.clone(),
            permission: "edits".into(),
            mode,
            ..Default::default()
        }
    }
    fn run(&self, request: &Request) -> Vec<Value> {
        let mut events = vec![];
        let engine = self.engine();
        engine
            .execute(request, &AtomicBool::new(false), |e| events.push(e))
            .unwrap();
        assert!(engine.tiers.lock().unwrap().iter().all(|t| t.active == 0));
        events
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.folder.join(name))
            .unwrap()
            .replace("\r\n", "\n")
    }
    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.folder.join(name), text).unwrap();
    }
    fn record(&self, events: &[Value]) {
        let mut db = Store::open(&self.home()).unwrap();
        for e in events {
            db.append(e).unwrap();
        }
    }
}
fn kind<'a>(events: &'a [Value], name: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == name).collect()
}
fn levels(events: &[Value]) -> Vec<u64> {
    kind(events, "dispatch")
        .iter()
        .map(|e| e["level"].as_u64().unwrap())
        .collect()
}
fn plan_reply(parts: Value) -> String {
    format!("reply:{}", json!({"subtasks":parts}))
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn parts_work_in_isolated_copies_and_merge() {
    let plan = plan_reply(
        json!([{"task":"@write a.txt A","level":1},{"task":"@write b.txt B","level":4},{"task":"@write c.txt C","level":9}]),
    );
    let mut f = Fixture::new([OK, OK, "fail"], &plan);
    // Balances would move a level 1 part, so keep the ladder predictable.
    f.cfg["max_parallel"] = json!(2);
    f.write("base.txt", "antes\n");
    f.write(".gitignore", "modules/\n*.log\n");
    for dir in ["modules", "vazia", "logs"] {
        std::fs::create_dir(f.folder.join(dir)).unwrap();
    }
    f.write("modules/dep.js", "dependência");
    f.write("logs/x.log", "log");
    let events = f.run(&f.request("grande", Mode::Plan));
    assert_eq!(
        (f.read("a.txt"), f.read("b.txt")),
        ("A\n".into(), "B\n".into()),
        "{events:#?}"
    );
    assert!(
        !f.folder.join("c.txt").exists(),
        "failed parts are discarded"
    );
    assert_eq!(f.read("base.txt"), "antes\n");
    assert_eq!(f.read("modules/dep.js"), "dependência");
    let mut merged: Vec<_> = kind(&events, "merge")
        .iter()
        .map(|e| e["files"].clone())
        .collect();
    merged.sort_by_key(Value::to_string);
    assert_eq!(merged, [json!(["a.txt"]), json!(["b.txt"])]);
    let end = events.last().unwrap();
    assert_eq!(
        (end["type"].as_str(), end["status"].as_str()),
        (Some("plan_end"), Some("partial"))
    );
    assert_eq!(std::fs::read_dir(f.home().join("work")).unwrap().count(), 0);

    // Only the failed part runs again.
    let old = events[0]["run"].as_str().unwrap().to_owned();
    f.cfg["warriors"]["claude"]["cmd"][3] = json!(OK);
    let events = f.run(&f.request("", Mode::Resume(old.clone())));
    assert_eq!(levels(&events), [9], "{events:#?}");
    assert_eq!(f.read("c.txt"), "C\n");
    assert_eq!(events.last().unwrap()["status"], "ok");
    assert!(!plan::resumable(&Store::open(&f.home()).unwrap(), &old).unwrap());
    let again = f.request("", Mode::Resume(old));
    assert!(
        f.engine()
            .execute(&again, &AtomicBool::new(false), |_| {})
            .is_err()
    );
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn conflicts_are_resolved_by_an_agent() {
    let plan = plan_reply(
        json!([{"task":"@write f.txt A","level":1},{"task":"@write f.txt B","level":1}]),
    );
    let f = Fixture::new([OK; 3], &plan);
    f.write("f.txt", "x\n");
    let events = f.run(&f.request("grande", Mode::Plan));
    let text = f.read("f.txt");
    let mut lines: Vec<_> = text.split_whitespace().collect();
    lines.sort();
    assert_eq!(lines, ["A", "B"], "{events:#?}");
    assert_eq!(kind(&events, "merge")[1]["conflicts"], json!(["f.txt"]));
    assert_eq!(kind(&events, "merged")[0]["ok"], true);
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn dependencies_wait_and_failures_stop_dependents() {
    let plan =
        plan_reply(json!([{"task":"backend","level":4},{"task":"frontend","level":7,"after":[1]}]));
    let mut f = Fixture::new([OK, "sleep1", OK], &plan);
    f.cfg["max_parallel"] = json!(1);
    let events = f.run(&f.request("grande", Mode::Plan));
    assert_eq!(events.last().unwrap()["status"], "ok");
    let at = |k: &str, level: u64| {
        events
            .iter()
            .position(|e| e["type"] == k && e["level"] == level)
            .unwrap()
    };
    assert!(at("result", 4) < at("dispatch", 7));
    let front = kind(&events, "task")[1]["task"].as_str().unwrap();
    assert!(front.contains("JÁ FEITO ANTES") && front.contains("[1] backend\nfeito"));
    for name in ["gemini", "chatgpt", "claude"] {
        f.cfg["warriors"][name]["cmd"][3] = json!("fail");
    }
    std::fs::write(
        f.temp.path().join("orchestrator.txt"),
        plan_reply(json!([{"task":"backend","level":9},{"task":"frontend","level":1,"after":[1]}])),
    )
    .unwrap();
    let events = f.run(&f.request("outra", Mode::Plan));
    assert_eq!(kind(&events, "task").len(), 1);
    assert!(
        events.last().unwrap()["answer"]
            .as_str()
            .unwrap()
            .contains("não rodou")
    );
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn models_pass_results_and_resume_at_the_next_step() {
    let mut f = Fixture::new([OK; 3], r#"reply:{"level": 2}"#);
    let mut req = f.request("Crie algo", Mode::Single);
    req.strategy = Some("dupla".into());
    let events = f.run(&req);
    assert_eq!(levels(&events), [2, 8], "{events:#?}");
    let review = kind(&events, "task")[1]["task"].as_str().unwrap();
    assert!(review.contains("REVISOR.") && review.contains("RESULTADO DA ETAPA ANTERIOR:\nfeito"));

    req.strategy = Some("conselho".into());
    let events = f.run(&req);
    let mut first = levels(&events);
    assert_eq!(first.pop(), Some(9));
    first.sort();
    assert_eq!(first, [2, 5, 8]);
    assert!(
        kind(&events, "task")[3]["task"]
            .as_str()
            .unwrap()
            .contains("[Proposta 3]")
    );

    // The process stopped after the first receipt, and the settings changed later.
    let steps = f.cfg["strategies"]["dupla"]["steps"].clone();
    f.record(&[
        json!({"run":"old","type":"plan_start","task":"t","cwd":f.folder,"strategy":"dupla"}),
        json!({"run":"old","type":"planned","subtasks":["Executor","Revisor"],"receipts":true,"steps":steps,"task":"t","deps":[[],[0]]}),
        json!({"run":"old","type":"part_ready","part":0,"answer":"feito","base":2}),
        json!({"run":"old","type":"plan_end","status":"interrupted"}),
    ]);
    f.cfg["strategies"]["dupla"]["steps"][1]["level"] = json!(9);
    let events = f.run(&f.request("", Mode::Resume("old".into())));
    assert_eq!(levels(&events), [8], "{events:#?}");
    assert_eq!(events.last().unwrap()["status"], "ok");
    assert_eq!(events[0]["strategy"], "dupla");
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn verification_stops_a_false_success() {
    let mut f = Fixture::new([OK; 3], r#"reply:{"level": 1}"#);
    f.cfg["verify_cmd"] = json!("if exist quebrado.txt (echo FAILED t::x& exit /b 1)");
    let mut req = f.request("@write quebrado.txt x", Mode::Single);
    req.level = Some(1);
    let events = f.run(&req);
    assert_eq!(kind(&events, "verify_baseline")[0]["ok"], true);
    assert_eq!(
        kind(&events, "result")[0]["status"],
        "unverified",
        "{events:#?}"
    );
    assert_eq!(kind(&events, "verify")[0]["regressions"], json!(["t::x"]));
    assert_eq!(levels(&events)[..2], [1, 4]);
    // The same failure existed before this task, so it does not escalate.
    let events = f.run(&req);
    assert_eq!(kind(&events, "run_end")[0]["status"], "ok");
    assert_eq!(kind(&events, "run_end")[0]["attempts"], 1);
}

#[test]
fn interrupted_merge_never_overwrites_later_edits() {
    let f = Fixture::new([OK; 3], OK);
    let home = f.home();
    std::fs::create_dir(&home).unwrap();
    for name in ["a.txt", "b.txt"] {
        f.write(name, "old");
    }
    let shadow = Shadow::new(&home, &f.folder).unwrap();
    let before = shadow.snapshot().unwrap();
    for name in ["a.txt", "b.txt"] {
        f.write(name, "new");
    }
    let after = shadow.snapshot().unwrap();
    f.record(&[
        json!({"run":"half","type":"plan_start","task":"x","cwd":f.folder}),
        json!({"run":"half","type":"planned","subtasks":["a"],"deps":[[]],"receipts":true}),
        json!({"run":"half","type":"merge_pending","part":0,"before":before,"after":after,"files":["a.txt","b.txt"],"conflicts":[],"answer":"done"}),
        json!({"run":"half","type":"plan_end","status":"interrupted"}),
    ]);
    let resume = || {
        f.engine().execute(
            &f.request("", Mode::Resume("half".into())),
            &AtomicBool::new(false),
            |_| {},
        )
    };
    f.write("b.txt", "old");
    let error = resume().unwrap_err().to_string();
    assert!(
        error.contains("aplicados: a.txt; não aplicados: b.txt"),
        "{error}"
    );
    f.write("a.txt", "manual");
    let error = resume().unwrap_err().to_string();
    assert!(error.contains("editados depois: a.txt"), "{error}");
    assert_eq!(f.read("a.txt"), "manual");
    for name in ["a.txt", "b.txt"] {
        f.write(name, "new");
    }
    f.write("other.txt", "unrelated");
    resume().unwrap();
    let db = Store::open(&home).unwrap();
    assert_eq!(db.of_types(&["dispatch"]).unwrap().len(), 0);
    assert_eq!(
        db.of_types(&["plan_end"]).unwrap().last().unwrap()["status"],
        "ok"
    );
}

fn until(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn queue_survives_restart_and_runs_projects_in_parallel() {
    let f = Fixture::new([OK, "sleep1", OK], OK);
    let other = f.temp.path().join("outro");
    std::fs::create_dir(&other).unwrap();
    let mut waiting = f.request("persistida", Mode::Single);
    waiting.level = Some(1);
    Store::open(&f.home())
        .unwrap()
        .enqueue(
            &serde_json::to_string(&waiting).unwrap(),
            &json!({"type":"queued","run":"saved"}),
        )
        .unwrap();
    f.record(&[json!({"run":"dead","type":"task","task":"x"})]);
    let runner = Runner::open(f.engine(), || {}).unwrap();
    assert!(
        Runner::open(f.engine(), || {}).is_err(),
        "one process per profile"
    );
    let db = Store::open(&f.home()).unwrap();
    let status = |id: &str| {
        db.run(id)
            .unwrap()
            .iter()
            .find(|e| e["type"] == "run_end")
            .map(|e| e["status"].as_str().unwrap().to_owned())
    };
    assert_eq!(status("dead").as_deref(), Some("interrupted"));
    until("saved request", || status("saved").is_some());
    assert_eq!(
        status("saved").as_deref(),
        Some("ok"),
        "{:#?}",
        db.run("saved")
    );
    assert!(db.queued().unwrap().is_empty());
    until("first run", || runner.active().is_empty());

    let slow = |folder: &Path| Request {
        level: Some(4),
        folder: folder.into(),
        ..f.request("lenta", Mode::Single)
    };
    let first = runner.submit(slow(&f.folder)).unwrap();
    let second = runner.submit(slow(&f.folder)).unwrap();
    let third = runner.submit(slow(&other)).unwrap();
    until("two projects", || runner.active().len() == 2);
    assert_eq!(runner.waiting(&f.folder).len(), 1);
    runner.cancel(&second).unwrap();
    until("all runs", || runner.active().is_empty());
    assert_eq!(
        [&first, &second, &third].map(|id| status(id).unwrap()),
        ["ok", "cancelled", "ok"]
    );
    assert!(!db.run(&second).unwrap().iter().any(|e| e["type"] == "task"));
    let last = runner.submit(slow(&f.folder)).unwrap();
    until("start", || !runner.active().is_empty());
    runner.close();
    until("closing", || status(&last).as_deref() == Some("cancelled"));
}

#[test]
#[ignore = "uses the V2 Python CLI test double"]
fn cancelling_a_plan_stops_every_part() {
    let plan = plan_reply(json!([{"task":"um","level":4},{"task":"dois","level":4}]));
    let f = Fixture::new([OK, "sleep", OK], &plan);
    let cancel = AtomicBool::new(false);
    let mut events = vec![];
    f.engine()
        .execute(&f.request("grande", Mode::Plan), &cancel, |e| {
            if e["type"] == "dispatch" {
                cancel.store(true, Ordering::Relaxed);
            }
            events.push(e);
        })
        .unwrap();
    assert_eq!(events.last().unwrap()["status"], "cancelled");
    assert_eq!(std::fs::read_dir(f.home().join("work")).unwrap().count(), 0);
}

#[test]
fn statistics_and_estimates_use_recorded_costs() {
    let f = Fixture::new([OK; 3], OK);
    f.record(&[
        json!({"run":"a","ts":now(),"type":"classified","level":2,"tokens":100}),
        json!({"run":"a","ts":now(),"type":"result","warrior":"gemini","level":2,"attempt":1,"status":"escalate","tokens":300,"ms":10}),
        json!({"run":"a","ts":now(),"type":"result","warrior":"chatgpt","level":5,"attempt":2,"status":"ok","tokens":600,"ms":30}),
        json!({"run":"a","ts":now(),"type":"verify","ok":true,"regressions":[]}),
        json!({"run":"a","ts":now(),"type":"run_end","status":"ok","attempts":2,"ms":40}),
        json!({"run":"b","ts":now(),"type":"classified","level":1,"triaged":true,"tokens":0}),
    ]);
    let db = Store::open(&f.home()).unwrap();
    let s = stats::stats(&db, &f.cfg).unwrap();
    assert_eq!(
        (s["tokens_total"].as_u64(), s["saved"]["tokens"].as_u64()),
        (Some(1000), Some(100))
    );
    assert_eq!(s["quality"]["tokens_per_verified"], 1000);
    assert_eq!(s["first_try"]["2"], json!({"runs":1,"ok":0}));
    let e = stats::estimate(&db, &f.engine(), "Refatore tudo", Some("dupla"), None).unwrap();
    assert_eq!(e["parts"][0]["tokens"], 100);
    assert_eq!(e["parts"][2]["tokens"], 7841);
    let e = stats::estimate(&db, &f.engine(), "Refatore tudo", None, Some(5)).unwrap();
    assert_eq!(
        (e["total"].as_u64(), e["level"].as_u64()),
        (Some(600), Some(5))
    );
}
