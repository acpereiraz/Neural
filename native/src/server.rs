//! The local API used by the page, on 127.0.0.1 only. The routes and replies follow V2.
use crate::{
    attach, cli,
    engine::{Engine, Mode, Request, Result, now},
    mcp, plan,
    projects::Projects,
    protocol,
    review::{Revision, Shadow},
    runner::Runner,
    settings, stats,
    store::Store,
    usage::{self, Sample},
};
use include_dir::{Dir, include_dir};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tiny_http::{Header, Method, Response};

const PAGE: &str = include_str!("../../view.html");
static VENDOR: Dir = include_dir!("$CARGO_MANIFEST_DIR/../vendor");
/// A stable address keeps the theme and the language that the page stores per origin.
const PORT: u16 = 47615;

struct Reader {
    next: f64,
    sample: Sample,
}
struct State {
    runner: Runner,
    token: String,
    port: u16,
    stop: AtomicBool,
    balances: [Mutex<Reader>; 3],
    /// Last test of each MCP server, by project and name.
    health: Mutex<HashMap<(String, String), Value>>,
    /// Makes the duplicate check and the submission one step.
    submit: Mutex<()>,
}
#[derive(Clone)]
pub struct Server(Arc<State>);
type Reply = Result<(u16, Value)>;

fn ok(v: Value) -> Reply {
    Ok((200, v))
}
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn header<'a>(req: &'a tiny_http::Request, name: &'static str) -> &'a str {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map_or("", |h| h.value.as_str())
}
fn field(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("static header")
}
fn unescape(value: &str) -> String {
    url::form_urlencoded::parse(format!("v={}", value.replace('+', "%2B")).as_bytes())
        .next()
        .map_or(String::new(), |(_, v)| v.into_owned())
}
/// Read .git directly, so changing projects does not start a process.
fn branch(folder: &Path) -> String {
    let git = folder.join(".git");
    let dir = match std::fs::read_to_string(&git) {
        Ok(link) => folder.join(link.trim().strip_prefix("gitdir: ").unwrap_or("")),
        Err(_) => git,
    };
    let head = std::fs::read_to_string(dir.join("HEAD")).unwrap_or_default();
    match head.trim().strip_prefix("ref: refs/heads/") {
        Some(name) => name.into(),
        None => head.trim().chars().take(7).collect(),
    }
}
/// Newest revision that was not undone.
fn revision(events: &[Value]) -> Option<&Value> {
    events
        .iter()
        .rev()
        .find(|e| matches!(text(e, "type"), "changes" | "undone"))
        .filter(|e| e["type"] == "changes")
}
fn skills(engine: &Engine) -> Value {
    let on = engine.config["skills"].as_array();
    let installed: Vec<_> = settings::skills(&engine.home)
        .into_iter()
        .map(|(name, body)| {
            let chars = body.chars().count();
            json!({"name":name,"chars":chars,"tokens":chars/4,
                "enabled":on.is_some_and(|l|l.iter().any(|n|*n==name)),
                "preview":body.chars().take(400).collect::<String>()})
        })
        .collect();
    json!({"installed":installed,"hub":settings::hub()})
}
fn routing(engine: &Engine) -> Value {
    let p = engine.preview(now());
    let name = |i: usize| text(&engine.config["tiers"][i], "warrior").to_owned();
    let provider = |level: u8| name(usize::from(level - 1) / 3);
    let mut providers = json!({});
    let mut routes = vec![];
    for i in 0..3 {
        let route = p.routes[i].as_ref();
        let (target, reason) = (
            route.map(|r| provider(r.level)),
            route.and_then(|r| r.reason),
        );
        routes.push(json!({"level":i*3+1,"provider":target,"reason":reason}));
        let tier = p.tiers[i];
        let capacity = tier
            .capacity
            .map(|c| json!({"left":c.left,"margin":c.margin,"minutes":c.minutes,"reset":c.reset}));
        providers[name(i)] = json!({"status":format!("{:?}",p.states[i]).to_lowercase(),
            "active":tier.active,"until":tier.paused_until,"capacity":capacity,
            "reason":reason,"alternative":target});
    }
    json!({"routes":routes,"providers":providers})
}

impl State {
    fn home(&self) -> PathBuf {
        self.runner.engine().home
    }
    fn db(&self) -> Result<Store> {
        Store::open(&self.home())
    }
    /// Only folders linked through the native picker can be used.
    fn project(&self, cwd: &str) -> Result<PathBuf> {
        Projects::load(&self.home())?
            .validate(Path::new(cwd))
            .map_err(|_| "Vincule a pasta pelo seletor de projetos antes de continuar.")?;
        Ok(cwd.into())
    }
    /// Events of a run and its project.
    fn events(&self, run: &str) -> Result<(PathBuf, Vec<Value>)> {
        let events = self.db()?.run(run)?;
        let start = events
            .iter()
            .find(|e| matches!(text(e, "type"), "task" | "plan_start"))
            .ok_or("Execução desconhecida")?;
        Ok((self.project(text(start, "cwd"))?, events))
    }
    fn balance(&self, name: &str) -> Reply {
        let i = cli::PROVIDERS
            .iter()
            .position(|p| p.0 == name)
            .ok_or("IA desconhecida")?;
        let engine = self.runner.engine();
        let merge = |sample: &Sample| engine.usage.lock().unwrap().merge(name, sample.clone());
        let claude = name == "claude";
        // Another request is already asking the CLI. Claude also publishes a local file.
        let mut reader = match self.balances[i].try_lock() {
            Ok(reader) => reader,
            Err(_) if claude => return ok(json!(usage::claude::cached().unwrap_or_default())),
            Err(_) => self.balances[i].lock().unwrap(),
        };
        let at = now();
        if at >= reader.next {
            let result = usage::read(name, &self.stop);
            reader.next = at
                + match (claude, result.is_ok()) {
                    (true, true) => 300.,
                    (true, false) => 30.,
                    _ => 45.,
                };
            match result {
                Ok(sample) => {
                    let reset = sample.windows.iter().filter_map(|w| w.reset);
                    for t in reset.filter(|t| claude && *t > at) {
                        reader.next = reader.next.min(t + 3.);
                    }
                    reader.sample = sample;
                }
                Err(_) if !claude => {
                    reader.sample = Sample {
                        checked: at,
                        windows: vec![],
                    }
                }
                Err(_) => {}
            }
        }
        if claude && let Ok(sample) = usage::claude::cached() {
            reader.sample = sample;
        }
        merge(&reader.sample);
        ok(json!(reader.sample))
    }
    fn doctor(&self, name: &str) -> Value {
        let engine = self.runner.engine();
        let spec = &engine.config["warriors"][name];
        let until = settings::state(&engine.home)["cooldown"][name]
            .as_f64()
            .filter(|t| *t > now())
            .unwrap_or(0.);
        let mut row = json!({"name":name,"cli":spec["cmd"][0],"install":spec["install"].as_str().unwrap_or(""),
            "login":spec["login"].as_str().unwrap_or(""),"found":false,"ok":false,"detail":"","cooldown":until});
        let report = cli::diagnose(spec, &self.stop);
        if report.health != cli::Health::Missing {
            row["found"] = json!(true);
            row["ok"] = json!(report.health == cli::Health::Ready);
            row["detail"] = json!(report.detail);
            row["version"] = json!(report.version);
        }
        if report.health == cli::Health::Timeout {
            row["timeout"] = json!(true);
        }
        row
    }
    fn snapshot(&self, run: &str) -> Reply {
        let db = self.db()?;
        let queued = db.queued()?.iter().any(|q| q.0 == run);
        let cursor = db.cursor()?;
        let events = db.run(run)?;
        if events.is_empty() && !queued {
            return Ok((404, json!({"error":"execução desconhecida"})));
        }
        let state = events
            .iter()
            .rev()
            .find(|e| matches!(text(e, "type"), "run_end" | "plan_end"))
            .and_then(|e| e["status"].as_str())
            .unwrap_or(if queued { "queued" } else { "running" });
        ok(
            json!({"run_id":run,"state":state,"revision":revision(&events).map(|e|&e["after"]),"cursor":cursor,"events":events}),
        )
    }
    fn get(&self, path: &str) -> Reply {
        let engine = self.runner.engine();
        if let Some(name) = path.strip_prefix("/usage/") {
            return match name {
                "routing" => ok(routing(&engine)),
                _ => self.balance(name),
            };
        }
        if let Some(run) = path.strip_prefix("/runs/") {
            return self.snapshot(run);
        }
        if let Some(name) = path.strip_prefix("/doctor/") {
            if !cli::PROVIDERS.iter().any(|p| p.0 == name) {
                return Ok((404, json!({"error":"IA desconhecida"})));
            }
            return ok(self.doctor(name));
        }
        ok(match path {
            "/stats" => stats::stats(&self.db()?, &engine.config)?,
            "/skills" => skills(&engine),
            "/config" => (*engine.config).clone(),
            "/doctor" => cli::PROVIDERS.iter().map(|p| self.doctor(p.0)).collect(),
            _ => return Ok((404, json!({"error":"rota desconhecida"}))),
        })
    }
    fn mcp(&self, data: &Value) -> Reply {
        let home = self.home();
        let project = self.project(text(data, "cwd"))?;
        let key = |name: &str| -> Result<_> { Ok((mcp::key(&project)?, name.to_owned())) };
        let name = text(data, "name");
        let op = data["op"].as_str().unwrap_or("list");
        let rows = mcp::list(&home, &project)?;
        match op {
            "list" => {}
            "save" | "delete" | "demo" => {
                let entry = match op {
                    "demo" => mcp::Entry::demo()?,
                    "delete" => rows
                        .iter()
                        .find(|r| r.name == name)
                        .cloned()
                        .ok_or("Servidor desconhecido")?,
                    _ => {
                        let mut row = data.clone();
                        if let Some(row) = row.as_object_mut() {
                            row.retain(|_, v| !v.is_null());
                        }
                        serde_json::from_value(row)?
                    }
                };
                let known = rows.iter().find(|r| r.name == entry.name);
                if op != "demo" || known.is_none() {
                    mcp::update(&home, &project, &entry, op == "delete")?;
                }
                // Changing only who can use the server keeps a test that passed.
                let same = known.is_some_and(|k| {
                    (&k.url, &k.command, &k.args, &k.fingerprint)
                        == (&entry.url, &entry.command, &entry.args, &entry.fingerprint)
                });
                let mut health = self.health.lock().unwrap();
                let key = key(&entry.name)?;
                if op != "save" || !same || health.get(&key).is_some_and(|h| h["ok"] != true) {
                    health.remove(&key);
                }
            }
            "test" => {
                let row = rows
                    .iter()
                    .find(|r| r.name == name)
                    .ok_or("Servidor desconhecido")?;
                let mut status = match mcp::probe(row, &project) {
                    Ok(tools) => json!({"ok":true,"tools":tools}),
                    Err(e) => json!({"ok":false,"error":protocol::redact(&e.to_string())}),
                };
                status["ts"] = json!(now());
                if mcp::list(&home, &project)?.contains(row) {
                    self.health.lock().unwrap().insert(key(name)?, status);
                }
            }
            _ => return Err("Operação MCP desconhecida".into()),
        }
        let catalog = mcp::Catalog::discover(&project);
        let mut servers = vec![];
        for row in mcp::list(&home, &project)? {
            let sessions = mcp::activity(&project, &row.name);
            let mut v = serde_json::to_value(&row)?;
            // The page reads these lists even when they are empty.
            if !row.command.is_empty() {
                v["args"] = json!(row.args);
            }
            v["health"] = json!(self.health.lock().unwrap().get(&key(&row.name)?));
            v["active"] = sessions.iter().map(|s| s.0.as_str()).collect();
            v["connected"] = sessions
                .iter()
                .filter(|s| s.1)
                .map(|s| s.0.as_str())
                .collect();
            if !row.source.is_empty() {
                v["changed"] = json!(row.resolve(&catalog).is_err());
            }
            servers.push(v);
        }
        let detected: Vec<_> = catalog
            .entries
            .values()
            .map(|e| {
                let mut v = json!(e);
                v["unsupported"] = json!(!catalog.supported(e));
                v
            })
            .collect();
        ok(json!({"servers":servers,"detected":detected,"errors":catalog.errors}))
    }
    fn undo(&self, run: &str) -> Reply {
        let (project, events) = self.events(run)?;
        let after = revision(&events).ok_or("Esta execução não tem alterações para desfazer")?;
        let shadow = Shadow::new(&self.home(), &project)?;
        let e = shadow.undo(&mut self.db()?, run, text(after, "after"))?;
        ok(json!({"restored":e["restored"],"kept":e["kept"],"errors":e["errors"]}))
    }
    fn review(&self, data: &Value) -> Reply {
        let items = data["revisions"]
            .as_array()
            .filter(|l| !l.is_empty())
            .ok_or("Informe as revisões")?;
        // Check everything first, so an outdated item does not leave half of the list accepted.
        let mut valid = vec![];
        for item in items {
            let (project, events) = self.events(text(item, "run"))?;
            let current = revision(&events).map(|e| e["after"].clone());
            if current.is_none() || current.as_ref() != Some(&item["after"]) {
                return Ok((
                    409,
                    json!({"error":"revisão desatualizada","after":current}),
                ));
            }
            valid.push((project, item));
        }
        let mut db = self.db()?;
        for (project, item) in valid {
            Shadow::new(&self.home(), &project)?.keep(
                &mut db,
                text(item, "run"),
                text(item, "after"),
            )?;
        }
        ok(json!({"ok":true}))
    }
    fn diff(&self, data: &Value) -> Reply {
        let (project, events) = self.events(text(data, "run"))?;
        let last = revision(&events);
        let after = last.map(|e| &e["after"]);
        if last.is_none() || data.get("after").is_some_and(|a| Some(a) != after) {
            return Ok((409, json!({"error":"revisão desatualizada","after":after})));
        }
        let rev: Revision = serde_json::from_value(last.unwrap().clone())?;
        let cursor = data["cursor"].as_u64().unwrap_or(0) as usize;
        let limit = data["limit"].as_u64().unwrap_or(20) as usize;
        let diff = Shadow::new(&self.home(), &project)?.diff(&rev, cursor, limit)?;
        let page: Vec<_> = rev.files.iter().skip(cursor).take(limit).collect();
        let binary: Vec<_> = page
            .iter()
            .filter(|f| f.add.is_none())
            .map(|f| &f.path)
            .collect();
        let next = Some(cursor + limit).filter(|n| *n < rev.files.len());
        ok(
            json!({"diff":diff,"after":rev.after,"total":rev.files.len(),"files":page,"binary":binary,"truncated":false,"next":next}),
        )
    }
    fn resume(&self, old: &str) -> Reply {
        let _guard = self.submit.lock().unwrap();
        let (folder, _) = self.events(old)?;
        let db = self.db()?;
        let again = |id: &str| ok(json!({"ok":true,"duplicate":true,"run_id":id}));
        let mode = Mode::Resume(old.into());
        for (id, payload) in db.queued()? {
            if serde_json::from_str::<Request>(&payload).is_ok_and(|r| r.mode == mode) {
                return again(&id);
            }
        }
        if !plan::resumable(&db, old)? {
            let next = db.of_types(&["plan_start"])?;
            return match next.iter().find(|e| e["resumed"] == old) {
                Some(e) => again(text(e, "run")),
                None => Err("Este plano não pode ser retomado".into()),
            };
        }
        let id = self.runner.submit(Request {
            folder,
            mode,
            permission: text(&self.runner.engine().config, "permission").into(),
            ..Default::default()
        })?;
        Ok((202, json!({"ok":true,"run_id":id})))
    }
    fn task(&self, data: &Value) -> Reply {
        let engine = self.runner.engine();
        let task = text(data, "task").trim();
        let level = match &data["level"] {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            v => Some(
                v.as_u64()
                    .or_else(|| v.as_str()?.parse().ok())
                    .filter(|n| (1..=9).contains(n))
                    .ok_or("Nível inválido")? as u8,
            ),
        };
        let strategy = data["strategy"].as_str().filter(|s| !s.is_empty());
        if strategy.is_some_and(|s| engine.config["strategies"][s].is_null()) {
            return Err("Modelo de orquestração desconhecido".into());
        }
        if task.is_empty() {
            return Err("Informe a tarefa".into());
        }
        let folder = self.project(text(data, "cwd"))?;
        let files: Vec<PathBuf> = match &data["attachments"] {
            Value::Null => vec![],
            v => serde_json::from_value(v.clone())?,
        };
        let draft = data["draft"].as_str().filter(|_| !files.is_empty());
        if !files.is_empty() {
            let dir = attach::folder(&engine.home, &folder, draft.unwrap_or(""))?;
            attach::describe(task, &files, &dir)?;
        }
        let mut request = Request {
            task: task.into(),
            folder,
            level,
            permission: text(&engine.config, "permission").into(),
            strategy: strategy.map(String::from),
            draft: draft.map(String::from),
            files,
            ..Default::default()
        };
        let mode = data["mode"].as_str().unwrap_or("single");
        request.mode = match mode {
            "plan" => Mode::Plan,
            "multi" => Mode::Multi,
            _ => Mode::Single,
        };
        let follows = text(data, "follows");
        if !follows.is_empty() {
            let (project, events) = self.events(follows)?;
            if dunce::canonicalize(project)? != dunce::canonicalize(&request.folder)? {
                return Err("A sessão pertence a outro projeto".into());
            }
            let last = events
                .iter()
                .rev()
                .find(|e| {
                    e["type"] == "result"
                        && e["session"].is_string()
                        && matches!(text(e, "status"), "ok" | "blocked")
                })
                .ok_or("Essa execução não tem sessão para continuar")?;
            request.level = last["level"].as_u64().map(|n| n as u8);
            request.mode = Mode::Single;
            request.strategy = None;
            request.resume = Some((
                follows.into(),
                text(last, "warrior").into(),
                text(last, "session").into(),
            ));
        }
        let key: String = text(data, "key").chars().take(64).collect();
        let digest = format!("{:x}", Sha256::digest(data.to_string()));
        let _guard = self.submit.lock().unwrap();
        let mut db = self.db()?;
        if let Some((old, run)) = db.submission(&key)? {
            if old != digest {
                return Ok((
                    409,
                    json!({"error":"chave de envio já usada com outro pedido"}),
                ));
            }
            let (_, state) = self.snapshot(&run)?;
            return ok(json!({"ok":true,"mode":mode,"duplicate":true,"run_id":run,
                "state":state["state"],"revision":state["revision"]}));
        }
        let run = self.runner.submit(request)?;
        if !key.is_empty() {
            db.remember(&key, &digest, now(), &run)?;
        }
        Ok((
            202,
            json!({"ok":true,"mode":mode,"run_id":run,"state":"queued","revision":null,"duplicate":false}),
        ))
    }
    fn post(&self, path: &str, data: &Value) -> Reply {
        let engine = self.runner.engine();
        match path {
            "/task" => self.task(data),
            "/mcp" => self.mcp(data),
            "/undo" => self.undo(text(data, "run")),
            "/resume" => self.resume(text(data, "run")),
            "/review" | "/decisions" => self.review(data),
            "/diff" => self.diff(data),
            "/branch" => ok(json!({"branch":branch(&self.project(text(data,"cwd"))?)})),
            "/cancel" => {
                self.cancel(text(data, "run"))?;
                ok(json!({"ok":true}))
            }
            "/estimate" => {
                let level = &data["level"];
                let level = level.as_u64().or_else(|| level.as_str()?.parse().ok());
                ok(stats::estimate(
                    &self.db()?,
                    &engine,
                    text(data, "task"),
                    data["strategy"].as_str().filter(|s| !s.is_empty()),
                    level.filter(|n| (1..=9).contains(n)).map(|n| n as u8),
                )?)
            }
            "/cooldown/clear" => {
                let tiers = engine.config["tiers"].as_array();
                let i = tiers
                    .and_then(|l| l.iter().position(|t| t["warrior"] == data["warrior"]))
                    .ok_or("IA desconhecida")?;
                engine.pause_until(i, 0.)?;
                ok(json!({"ok":true}))
            }
            "/config" => {
                let config = settings::save(&engine.home, data)?;
                self.runner.configure(config.clone());
                ok(json!({"ok":true,"config":config}))
            }
            "/skills/install" => {
                let name = text(data, "name");
                settings::install_skill(&engine.home, name, text(data, "url"))?;
                ok(json!({"ok":true,"installed":name}))
            }
            _ => Ok((404, json!({"error":"rota desconhecida"}))),
        }
    }
    /// The page can stop one part. The queue only knows the request it belongs to.
    fn cancel(&self, run: &str) -> Result<()> {
        let events = self.db()?.run(run)?;
        let parent = events.iter().find_map(|e| e["parent"].as_str());
        self.runner.cancel(parent.unwrap_or(run))
    }
    fn attach(&self, req: &mut tiny_http::Request) -> Reply {
        let size = req.body_length().unwrap_or(0);
        if size == 0 || size > attach::LIMIT {
            return Ok((413, json!({"error":"anexo vazio ou maior que 20 MB"})));
        }
        let name = unescape(header(req, "X-File-Name"));
        let project = self.project(&unescape(header(req, "X-Neural-Project")))?;
        let dir = attach::folder(&self.home(), &project, header(req, "X-Neural-Draft"))?;
        let mut data = Vec::with_capacity(size);
        req.as_reader().take(size as u64).read_to_end(&mut data)?;
        let file = attach::save(&dir, &name, &data)?;
        ok(json!({"path":file,"name":name,"size":data.len()}))
    }
    fn api(&self, req: &mut tiny_http::Request) -> Reply {
        let path = req.url().to_owned();
        let token = header(req, "X-Neural-Token") == self.token;
        if *req.method() == Method::Get {
            if !token && (path.starts_with("/usage/") || path.starts_with("/runs/")) {
                return Ok((403, json!({"error":"proibido"})));
            }
            return self.get(&path);
        }
        if !token || *req.method() != Method::Post {
            return Ok((403, json!({"error":"proibido"})));
        }
        if path == "/attach" {
            return self.attach(req);
        }
        if req.body_length().unwrap_or(0) > 1_000_000 {
            return Ok((413, json!({"error":"pedido grande demais"})));
        }
        let mut body = vec![];
        req.as_reader().take(1_000_001).read_to_end(&mut body)?;
        match serde_json::from_slice::<Value>(&body) {
            Ok(data) if data.is_object() => self.post(&path, &data),
            _ => Ok((400, json!({"error":"JSON inválido"}))),
        }
    }
    /// Server-Sent Events: everything after the last event the page already has, then the live ones.
    fn stream(&self, req: tiny_http::Request) -> Result<()> {
        let mut last: i64 = header(&req, "Last-Event-ID").parse().unwrap_or(0);
        let db = self.db()?;
        let mut out = req.into_writer();
        out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n")?;
        while !self.stop.load(Ordering::Relaxed) {
            let rows = db.events(last, 1000)?;
            let full = rows.len() == 1000;
            let mut chunk = String::new();
            for (seq, event) in rows {
                chunk.push_str(&format!("id: {seq}\ndata: {event}\n\n"));
                last = seq;
            }
            if chunk.is_empty() {
                chunk.push_str(": ping\n\n");
            }
            out.write_all(chunk.as_bytes())?;
            out.flush()?;
            if !full {
                std::thread::sleep(Duration::from_millis(300));
            }
        }
        Ok(())
    }
    fn serve(&self, mut req: tiny_http::Request) {
        // The Host check stops a website that points its own domain at 127.0.0.1.
        let local = [
            format!("127.0.0.1:{}", self.port),
            format!("localhost:{}", self.port),
        ]
        .contains(&header(&req, "Host").to_owned());
        let send = |req: tiny_http::Request, code: u16, kind: &str, cache: &str, body: Vec<u8>| {
            let _ = req.respond(
                Response::new(
                    code.into(),
                    vec![field("Content-Type", kind), field("Cache-Control", cache)],
                    Cursor::new(&body),
                    Some(body.len()),
                    None,
                )
                .with_chunked_threshold(usize::MAX),
            );
        };
        let get = *req.method() == Method::Get;
        let path = req.url().split('?').next().unwrap_or("").to_owned();
        if local && get {
            if path == "/" {
                let page = PAGE.replace("__NEURAL_TOKEN__", &self.token);
                return send(
                    req,
                    200,
                    "text/html; charset=utf-8",
                    "no-store",
                    page.into(),
                );
            }
            if path == "/events" {
                // The page closes this connection whenever it reloads.
                let _ = self.stream(req);
                return;
            }
            let file = path
                .strip_prefix("/vendor/")
                .and_then(|p| VENDOR.get_file(p));
            let kind = match Path::new(&path).extension().and_then(|e| e.to_str()) {
                Some("js") => Some("text/javascript; charset=utf-8"),
                Some("woff2") => Some("font/woff2"),
                _ => None,
            };
            if let (Some(file), Some(kind)) = (file, kind) {
                return send(req, 200, kind, "max-age=86400", file.contents().into());
            }
        }
        let (code, value) = if local {
            self.api(&mut req)
                .unwrap_or_else(|e| (400, json!({"error":protocol::redact(&e.to_string())})))
        } else {
            (403, json!({"error":"proibido"}))
        };
        send(
            req,
            code,
            "application/json; charset=utf-8",
            "no-store",
            value.to_string().into(),
        );
    }
}
impl Server {
    pub fn start(runner: Runner) -> Result<Self> {
        let http = tiny_http::Server::http(("127.0.0.1", PORT))
            .or_else(|_| tiny_http::Server::http(("127.0.0.1", 0)))
            .map_err(|e| e.to_string())?;
        let port = http
            .server_addr()
            .to_ip()
            .ok_or("Endereço inválido")?
            .port();
        let reader = || {
            Mutex::new(Reader {
                next: 0.,
                sample: Sample::default(),
            })
        };
        let state = Arc::new(State {
            runner,
            token: crate::engine::new_id(),
            port,
            stop: AtomicBool::new(false),
            balances: [reader(), reader(), reader()],
            health: Mutex::default(),
            submit: Mutex::default(),
        });
        let shared = state.clone();
        std::thread::spawn(move || {
            for request in http.incoming_requests() {
                let state = shared.clone();
                std::thread::spawn(move || state.serve(request));
            }
        });
        Ok(Self(state))
    }
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.0.port)
    }
    pub fn token(&self) -> &str {
        &self.0.token
    }
    /// Stops the agents and the balance readers. Waiting requests stay in the queue.
    pub fn close(&self) {
        self.0.stop.store(true, Ordering::Relaxed);
        self.0.runner.close();
    }
}
