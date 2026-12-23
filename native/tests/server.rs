use neural::{cli, engine::Engine, runner::Runner, server::Server, store::Store};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct App {
    dir: tempfile::TempDir,
    server: Server,
}
impl App {
    /// One linked project, and AIs that cannot be found.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projeto");
        fs::create_dir_all(&project).unwrap();
        let home = dir.path().join("perfil");
        fs::create_dir_all(&home).unwrap();
        let root = dunce::canonicalize(&project).unwrap();
        let prefs = json!({"neural.projects":json!([{"path":project}]).to_string(),"neural.cwd":project,"roots":[[project,root]]});
        fs::write(home.join("projects.json"), prefs.to_string()).unwrap();
        let mut cfg = cli::defaults();
        for (name, _) in cli::PROVIDERS {
            cfg["warriors"][name]["cmd"][0] = json!("neural-missing-cli");
        }
        let runner = Runner::open(Engine::new(home, cfg)).unwrap();
        let server = Server::start(runner).unwrap();
        Self { dir, server }
    }
    fn home(&self) -> PathBuf {
        self.dir.path().join("perfil")
    }
    fn project(&self) -> PathBuf {
        self.dir.path().join("projeto")
    }
    fn request(&self, method: &str, path: &str) -> ureq::Request {
        ureq::request(method, &format!("{}{path}", self.server.url()))
            .timeout(Duration::from_secs(20))
    }
    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let request = self
            .request("POST", path)
            .set("X-Neural-Token", self.server.token());
        reply(request.send_string(&body.to_string()))
    }
    fn get(&self, path: &str) -> (u16, Value) {
        reply(
            self.request("GET", path)
                .set("X-Neural-Token", self.server.token())
                .call(),
        )
    }
    fn finish(&self, run: &str) -> Value {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            let state = self.get(&format!("runs/{run}")).1;
            if !["queued", "running"].contains(&state["state"].as_str().unwrap()) {
                return state;
            }
            assert!(Instant::now() < limit, "{state}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.server.close();
    }
}
fn reply(result: std::result::Result<ureq::Response, ureq::Error>) -> (u16, Value) {
    let response = match result {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(e) => panic!("{e}"),
    };
    let code = response.status();
    (
        code,
        serde_json::from_str(&response.into_string().unwrap()).unwrap(),
    )
}

#[test]
fn only_the_page_can_use_the_api() {
    let app = App::new();
    let page = app
        .request("GET", "")
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert!(page.contains(app.server.token()) && !page.contains("__NEURAL_TOKEN__"));
    for (method, path) in [
        ("POST", "task"),
        ("GET", "usage/routing"),
        ("GET", "runs/x"),
    ] {
        assert_eq!(reply(app.request(method, path).send_string("{}")).0, 403);
    }
    for path in ["", "config", "events"] {
        let foreign = app
            .request("GET", path)
            .set("Host", "example.com:80")
            .call();
        assert_eq!(reply(foreign).0, 403, "{path}");
    }
    let script = app
        .request("GET", "vendor/three/build/three.module.js")
        .call()
        .unwrap();
    assert!(script.content_type().contains("javascript"));
    for path in ["vendor/../view.html", "vendor/%2e%2e/config.json", "other"] {
        assert_eq!(app.get(path).0, 404);
    }
    assert_eq!(app.post("task", json!([])).0, 400);
}
#[test]
fn a_task_is_sent_once_and_only_to_a_linked_folder() {
    let app = App::new();
    let body = json!({"key":"k1","task":"Olá","cwd":app.project(),"level":"2","mode":"single"});
    let (code, sent) = app.post("task", body.clone());
    assert_eq!((code, &sent["state"]), (202, &json!("queued")), "{sent}");
    let (code, again) = app.post("task", body.clone());
    assert_eq!(
        (code, &again["duplicate"], &again["run_id"]),
        (200, &json!(true), &sent["run_id"])
    );
    let mut other = body.clone();
    other["task"] = json!("Outra");
    assert_eq!(app.post("task", other).0, 409);
    for (key, value) in [
        ("cwd", json!(app.dir.path())),
        ("level", json!(10)),
        ("task", json!(" ")),
        ("strategy", json!("nenhuma")),
        ("follows", json!("x")),
    ] {
        let mut bad = body.clone();
        bad["key"] = json!("k2");
        bad[key] = value;
        assert_eq!(app.post("task", bad).0, 400, "{key}");
    }
    let state = app.finish(sent["run_id"].as_str().unwrap());
    assert_ne!(state["state"], "ok");
    assert_eq!(state["events"][0]["type"], "queued");
}
#[test]
fn the_event_stream_resumes_after_the_last_event() {
    let app = App::new();
    let mut db = Store::open(&app.home()).unwrap();
    for n in 1..=3 {
        db.append(&json!({"run":"r","type":"note","n":n})).unwrap();
    }
    let read = |last: &str| {
        let stream = app
            .request("GET", "events")
            .set("Last-Event-ID", last)
            .call()
            .unwrap();
        let mut lines = BufReader::new(stream.into_reader()).lines();
        let mut next = move || {
            lines
                .by_ref()
                .map(|l| l.unwrap())
                .find(|l| l.starts_with("data: "))
                .unwrap()
        };
        let first = next();
        (first, next)
    };
    assert!(read("0").0.ends_with(r#""n":1}"#));
    let (first, mut next) = read("2");
    assert!(first.ends_with(r#""n":3}"#), "{first}");
    db.append(&json!({"run":"r","type":"note","n":4})).unwrap();
    assert!(next().ends_with(r#""n":4}"#));
}
#[test]
fn review_diff_and_undo_use_the_current_revision() {
    use neural::review::Shadow;
    let app = App::new();
    let (home, project) = (app.home(), app.project());
    let write = |name: &str, text: &str| fs::write(project.join(name), text).unwrap();
    write("a.txt", "antes\n");
    let shadow = Shadow::new(&home, &project).unwrap();
    let before = shadow.snapshot().unwrap();
    write("a.txt", "depois\n");
    write("b.txt", "novo\n");
    let after = shadow.snapshot().unwrap();
    let mut event = json!(shadow.changes(&before, &after).unwrap());
    event["type"] = json!("changes");
    event["run"] = json!("r");
    let mut db = Store::open(&home).unwrap();
    db.append(&json!({"run":"r","type":"task","task":"t","cwd":project}))
        .unwrap();
    db.append(&event).unwrap();

    let (code, page) = app.post(
        "diff",
        json!({"run":"r","after":after,"cursor":0,"limit":1}),
    );
    assert_eq!(
        (code, &page["total"], &page["next"]),
        (200, &json!(2), &json!(1))
    );
    assert!(page["diff"].as_str().unwrap().contains("+depois"));
    let (_, page) = app.post(
        "diff",
        json!({"run":"r","after":after,"cursor":1,"limit":1}),
    );
    assert_eq!(page["next"], Value::Null);
    assert_eq!(app.post("diff", json!({"run":"r","after":"x"})).0, 409);
    let revisions = |after: &str| json!({"revisions":[{"run":"r","after":after}]});
    assert_eq!(app.post("review", revisions("x")).0, 409);
    assert_eq!(app.post("review", revisions(&after)).0, 200);

    let (code, undone) = app.post("undo", json!({"run":"r"}));
    assert_eq!(
        (code, undone["restored"].as_array().unwrap().len()),
        (200, 2)
    );
    assert_eq!(
        fs::read_to_string(project.join("a.txt")).unwrap(),
        "antes\n"
    );
    assert!(!project.join("b.txt").exists());
    assert_eq!(app.post("undo", json!({"run":"r"})).0, 400);
}
#[test]
fn attachments_settings_and_servers() {
    let app = App::new();
    let project = app.project();
    let send = |project: &Path, data: &[u8]| {
        let cwd: String =
            url::form_urlencoded::byte_serialize(project.to_str().unwrap().as_bytes()).collect();
        reply(
            app.request("POST", "attach")
                .set("X-Neural-Token", app.server.token())
                .set("X-File-Name", "relat%C3%B3rio+1.txt")
                .set("X-Neural-Project", &cwd)
                .set("X-Neural-Draft", "6e0d1c1e-3b0e-4b57-9d1f-3a5f1f0b8a11")
                .send_bytes(data),
        )
    };
    let (code, file) = send(&project, b"conte\xc3\xbado");
    assert_eq!(
        (code, &file["name"]),
        (200, &json!("relatório+1.txt")),
        "{file}"
    );
    let mut saved = String::new();
    fs::File::open(file["path"].as_str().unwrap())
        .unwrap()
        .read_to_string(&mut saved)
        .unwrap();
    assert_eq!(saved, "conteúdo");
    assert_eq!(send(app.dir.path(), b"x").0, 400);
    assert_eq!(send(&project, b"").0, 413);

    let doctor = app.get("doctor/claude").1;
    assert_eq!(
        (&doctor["found"], &doctor["ok"]),
        (&json!(false), &json!(false))
    );
    let (code, config) = app.post("config", json!({"permission":"plan"}));
    assert_eq!(
        (code, &config["config"]["permission"]),
        (200, &json!("plan"))
    );
    assert_eq!(app.get("config").1["permission"], "plan");
    assert_eq!(app.post("config", json!({"permission":3})).0, 400);

    let stats = app.get("stats").1;
    assert_eq!(stats["levels"].as_object().unwrap().len(), 9);
    assert!(stats["warriors"]["gemini"]["calls"] == 0);

    fs::create_dir(project.join(".git")).unwrap();
    fs::write(project.join(".git/HEAD"), "ref: refs/heads/teste/um\n").unwrap();
    assert_eq!(
        app.post("branch", json!({"cwd":project})).1["branch"],
        "teste/um"
    );

    let (code, list) = app.post("mcp", json!({"cwd":project,"op":"demo"}));
    assert_eq!(
        (code, &list["servers"][0]["name"]),
        (200, &json!("neural_demo")),
        "{list}"
    );
    let (_, list) = app.post(
        "mcp",
        json!({"cwd":project,"op":"delete","name":"neural_demo"}),
    );
    assert_eq!(list["servers"], json!([]));
    assert_eq!(app.post("mcp", json!({"cwd":app.dir.path()})).0, 400);
}
