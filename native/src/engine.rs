use crate::{
    attach, cli,
    invoke::{Invocation, strings},
    protocol::{self, Reply},
    review::Shadow,
    routing::{self, Tier},
    settings,
    store::Store,
    verify,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
const WORKER: &str = "Você faz parte de uma equipe de IAs. Se a tarefa estiver além da sua capacidade, responda apenas com uma linha 'ESCALAR: <nível 1-9 que ela exige> <motivo>'. Se só o usuário pode destravar (uma decisão, senha, acesso ou arquivo que não existe), não adivinhe: responda apenas com uma linha 'BLOQUEADO: <a pergunta para o usuário>'. Ao terminar, diga em uma linha o que você verificou. Responda no idioma em que a tarefa foi escrita.\n\nTAREFA:\n";
const NO_COMMANDS: &str = "Neste modo você não pode executar comandos de terminal: qualquer tentativa encerra sua vez. Use só as ferramentas de ler, buscar e editar arquivos. O Neural roda a verificação depois. Se um comando for indispensável para a tarefa, escale.\n\n";
/// Agy ends the whole turn when it asks for a command without a terminal to approve it.
/// It also has no tool to list or search files, so it gets their names.
fn limits(provider: &str, permission: &str, root: &Path) -> String {
    if provider != "gemini" || !matches!(permission, "edits" | "auto") {
        return String::new();
    }
    let files = listing(root);
    if files.is_empty() {
        return NO_COMMANDS.into();
    }
    format!(
        "{NO_COMMANDS}ARQUIVOS DO PROJETO:\n{}\n\n",
        files.join("\n")
    )
}
/// Files nearest to the root first.
// shortcut: 300 names and a fixed list of ignored folders, use .gitignore if large projects need it
fn listing(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = std::collections::VecDeque::from([root.to_owned()]);
    while let Some(folder) = folders.pop_front() {
        let mut entries: Vec<_> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(info) = entry.path().symlink_metadata() else {
                continue;
            };
            if name.starts_with('.') || crate::review::link(&info) {
                continue;
            }
            if info.is_dir() {
                if ![
                    "node_modules",
                    "target",
                    "dist",
                    "build",
                    "venv",
                    "__pycache__",
                ]
                .contains(&name.as_str())
                {
                    folders.push_back(entry.path());
                }
            } else if let Ok(path) = entry.path().strip_prefix(root) {
                files.push(path.to_string_lossy().replace('\\', "/"));
                if files.len() == 300 {
                    files.push("… (há mais arquivos)".into());
                    return files;
                }
            }
        }
    }
    files
}
static SIMPLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\W*(liste|listar|list|mostre|mostrar|show|qual|quais|what|which|o que|explique|explain|renomeie|rename|conte|count|encontre|find|procure|search|leia|read|resuma|summari[sz]e|traduza|translate|responda|answer|rode|run|execute|verifique|check|onde|where|como|how|diga|say|imprima|print)\b").unwrap()
});
static HARD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)refator|refactor|arquitet|architect|bug|erro|error|falh|fail|segur|secur|test|migr|deploy|banco|database|autentic|auth|perform|otimiz|optimi|concorr|race|deadlock|todo o projeto|whole project|implement|crie|create|build|\x60{3}|corrij|conserte|\bfix|quebr|broken|errad|wrong|por ?qu[eê]|\bwhy\b|vulnerab|design|leak|vazament|thread|async|paralel|reescrev|rewrite|inteir|entire|todos os arquivos|all files").unwrap()
});
pub(crate) fn simple(task: &str) -> bool {
    let t = task.trim();
    t.chars().count() <= 160 && !t.contains('\n') && SIMPLE.is_match(t) && !HARD.is_match(t)
}
#[derive(Clone)]
pub struct Engine {
    pub config: Arc<Value>,
    pub home: PathBuf,
    pub usage: Arc<Mutex<crate::usage::Book>>,
    pub tiers: Arc<Mutex<[Tier; 3]>>,
    slots: Arc<(Mutex<u64>, Condvar)>,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    /// The orchestration model selected in the request or in the settings.
    #[default]
    Single,
    /// The orchestrator splits the task and the parts run in isolated copies.
    Plan,
    /// One independent task per line.
    Multi,
    /// Continue an interrupted plan or model without repeating finished parts.
    Resume(String),
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub task: String,
    pub folder: PathBuf,
    pub level: Option<u8>,
    pub permission: String,
    /// Previous run, provider and session.
    pub resume: Option<(String, String, String)>,
    pub mode: Mode,
    pub strategy: Option<String>,
    pub draft: Option<String>,
    pub files: Vec<PathBuf>,
}
type Listener<'a> = Box<dyn FnMut(Value) + Send + 'a>;
/// Parallel parts share one writer, so the interface sees events in database order.
pub(crate) struct Sink<'a>(Mutex<(Store, Listener<'a>)>);
impl Sink<'_> {
    pub fn emit(&self, run: &str, mut event: Value) -> Result<()> {
        event["v"] = json!(1);
        event["ts"] = json!(now());
        event["run"] = json!(run);
        let mut inner = self.0.lock().unwrap();
        inner.0.append(&event)?;
        (inner.1)(event);
        Ok(())
    }
    pub fn all(&self, events: &[Value]) -> Result<()> {
        let mut inner = self.0.lock().unwrap();
        inner.0.append_all(events)?;
        for e in events {
            (inner.1)(e.clone());
        }
        Ok(())
    }
    pub fn read<T>(&self, query: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        query(&self.0.lock().unwrap().0)
    }
}

struct Reservation {
    tiers: Arc<Mutex<[Tier; 3]>>,
    index: usize,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.tiers.lock().unwrap()[self.index].active -= 1;
    }
}
struct Slot(Arc<(Mutex<u64>, Condvar)>);
impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.0.lock().unwrap() -= 1;
        self.0.1.notify_all();
    }
}

/// Everything shared by the runs of one request.
pub(crate) struct Job<'a, 's> {
    pub engine: &'a Engine,
    pub sink: &'a Sink<'s>,
    pub cancel: &'a AtomicBool,
    pub project: &'a Shadow,
    pub folder: &'a Path,
    pub permission: &'a str,
    pub attachments: PathBuf,
}
/// One task given to the escalation ladder.
#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    pub id: &'a str,
    pub task: &'a str,
    pub level: Option<u8>,
    pub parent: Option<&'a str>,
    pub part: Option<usize>,
    pub role: &'a str,
    /// Let plan balances move a level chosen by the orchestrator.
    pub auto: bool,
    pub resume: Option<&'a (String, String, String)>,
    pub work: &'a Shadow,
}
#[derive(Default, Debug, Clone)]
pub(crate) struct Outcome {
    pub status: &'static str,
    pub answer: String,
    pub level: u8,
    pub verified: bool,
    attempts: u32,
    spent: u64,
}
impl Outcome {
    pub fn ok(&self) -> bool {
        self.status == "ok"
    }
    fn stop(mut self, status: &'static str, answer: impl Into<String>) -> Self {
        self.status = status;
        self.answer = answer.into();
        self
    }
}
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
pub(crate) const NO_QUOTA: &str = "Todas as IAs restantes estão sem cota no momento.";

impl Engine {
    pub fn new(home: PathBuf, config: Value) -> Self {
        let mut tiers = [Tier::default(); 3];
        let state = settings::state(&home);
        for (i, tier) in tiers.iter_mut().enumerate() {
            let name = config["tiers"][i]["warrior"].as_str().unwrap_or("");
            tier.paused_until = state["cooldown"][name].as_f64().unwrap_or(0.);
        }
        Self {
            home,
            config: Arc::new(config),
            tiers: Arc::new(Mutex::new(tiers)),
            usage: Arc::default(),
            slots: Arc::default(),
        }
    }
    /// Apply new settings to later runs, keeping live counters and balances.
    pub fn with_config(&self, config: Value) -> Self {
        let fresh = Self::new(self.home.clone(), config);
        let mut tiers = self.tiers.lock().unwrap();
        for (tier, new) in tiers.iter_mut().zip(fresh.tiers.lock().unwrap().iter()) {
            tier.paused_until = new.paused_until;
        }
        drop(tiers);
        Self {
            config: fresh.config,
            ..self.clone()
        }
    }
    pub fn preview(&self, at: f64) -> crate::usage::Preview {
        let mut snapshot = *self.tiers.lock().unwrap();
        self.usage
            .lock()
            .unwrap()
            .apply(&self.config, &mut snapshot, at);
        crate::usage::Preview::new(snapshot, at)
    }
    /// Zero clears the pause.
    pub fn pause_until(&self, i: usize, until: f64) -> Result<()> {
        self.tiers.lock().unwrap()[i].paused_until = until;
        let name = self.config["tiers"][i]["warrior"].as_str().unwrap_or("");
        settings::update_state(&self.home, |s| {
            if !s["cooldown"].is_object() {
                s["cooldown"] = json!({});
            }
            s["cooldown"][name] = json!(until);
        })
    }
    fn pause(&self, i: usize) -> Result<()> {
        let minutes = self.config["quota_cooldown_minutes"]
            .as_f64()
            .unwrap_or(30.);
        self.pause_until(i, now() + minutes * 60.)
    }
    fn seconds(&self, key: &str, default: u64) -> Duration {
        Duration::from_secs(self.config[key].as_u64().unwrap_or(default))
    }
    /// Ask the orchestrator in an empty folder, so it does not read project files.
    /// Returns None when no provider has quota.
    pub(crate) fn orchestrate(
        &self,
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<(&str, io::Result<Reply>)>> {
        let cfg = &self.config;
        let orch = &cfg["orchestrator"];
        let tiers = cfg["tiers"].as_array().ok_or("Níveis ausentes")?;
        let index = tiers
            .iter()
            .position(|t| t["warrior"] == orch["warrior"])
            .ok_or("Orquestrador desconhecido")?;
        let snapshot = self.preview(now()).tiers;
        if snapshot[index].paused_until > now() {
            return Ok(None);
        }
        let Some(route) = routing::route(1 + index as u8 * 3, now(), &snapshot) else {
            return Ok(None);
        };
        let selected = (route.level - 1) as usize / 3;
        let tier = &tiers[selected];
        let provider = tier["warrior"].as_str().ok_or("Provedor inválido")?;
        let args = strings(if selected == index {
            &orch["args"]
        } else {
            &tier["agents"][0]["args"]
        })?;
        let cwd = self.home.join("classifier");
        std::fs::create_dir_all(&cwd)?;
        let call = Invocation {
            provider,
            spec: &cfg["warriors"][provider],
            args: &args,
            permission: "plan",
            session: None,
            cwd: &cwd,
            attachments: &self.home.join("attachments/empty"),
            timeout: self.seconds("classify_timeout_seconds", 120),
        };
        let reply = call.invoke(prompt, cancel, |_| {});
        match &reply {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            Ok(r) if r.status == "quota" => self.pause(selected)?,
            _ => {}
        }
        Ok(Some((provider, reply)))
    }

    pub fn execute(
        &self,
        request: &Request,
        cancel: &AtomicBool,
        emit: impl FnMut(Value) + Send,
    ) -> Result<()> {
        self.execute_as(&new_id(), request, cancel, emit)
    }
    /// Run a request under an id reserved by the queue. Failures always close the run.
    pub fn execute_as(
        &self,
        id: &str,
        request: &Request,
        cancel: &AtomicBool,
        emit: impl FnMut(Value) + Send,
    ) -> Result<()> {
        let sink = Sink(Mutex::new((Store::open(&self.home)?, Box::new(emit))));
        let result = self.start(id, request, cancel, &sink);
        if let Err(e) = &result {
            let rows = sink.read(|db| db.run(id))?;
            let has = |kind: &str| rows.iter().any(|e| e["type"] == kind);
            let status = if cancel.load(Ordering::Relaxed) {
                "cancelled"
            } else {
                "error"
            };
            let answer = protocol::redact(&e.to_string());
            if has("plan_start") && !has("plan_end") {
                sink.emit(
                    id,
                    json!({"type":"plan_end","status":status,"subtasks":0,"answer":answer}),
                )?;
            } else if !has("run_end") && !has("plan_end") {
                sink.emit(id, json!({"type":"run_end","status":status,"attempts":0,"tokens":0,"final_level":null,"ms":0,"answer":answer}))?;
            }
            if status == "cancelled" {
                return Ok(());
            }
        }
        result
    }
    fn start(&self, id: &str, request: &Request, cancel: &AtomicBool, sink: &Sink) -> Result<()> {
        let resumed = matches!(request.mode, Mode::Resume(_));
        if !request.folder.is_dir()
            || (request.task.trim().is_empty() && !resumed)
            || request.level.is_some_and(|v| !(1..=9).contains(&v))
        {
            return Err("Pasta, tarefa ou nível inválido".into());
        }
        let shadow = Shadow::new(&self.home, &request.folder)?;
        let _lock = match shadow.try_lock()? {
            Some(lock) => lock,
            None => {
                sink.emit(id, json!({"type":"waiting","reason":"folder"}))?;
                shadow.lock(cancel)?
            }
        };
        let mut job = Job {
            engine: self,
            sink,
            cancel,
            project: &shadow,
            folder: &request.folder,
            permission: &request.permission,
            attachments: self.home.join("attachments/empty"),
        };
        if let Mode::Resume(old) = &request.mode {
            return job.resume(id, old);
        }
        if let Some(draft) = &request.draft {
            job.attachments = attach::folder(&self.home, &request.folder, draft)?;
        }
        let with = |task: &str| attach::describe(task, &request.files, &job.attachments);
        if request.mode == Mode::Multi {
            let tasks: Vec<_> = request
                .task
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(with)
                .collect::<Result<_>>()?;
            return job.multi(id, &request.task, &tasks);
        }
        let task = with(&request.task)?;
        if request.mode == Mode::Plan {
            return job.plan(id, &task, request.draft.as_deref());
        }
        if request.resume.is_some() {
            job.solve(Run {
                level: request.level,
                resume: request.resume.as_ref(),
                ..job.run(id, &task)
            })?;
            return Ok(());
        }
        job.strategy(id, &task, request)
    }
}

impl Job<'_, '_> {
    pub fn run<'b>(&'b self, id: &'b str, task: &'b str) -> Run<'b> {
        Run {
            id,
            task,
            level: None,
            parent: None,
            part: None,
            role: "",
            auto: false,
            resume: None,
            work: self.project,
        }
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    fn slot(&self, run: &str) -> Result<Slot> {
        let limit = self.engine.config["max_parallel"].as_u64().unwrap_or(3);
        let (count, freed) = &*self.engine.slots;
        let mut active = count.lock().unwrap();
        if *active >= limit {
            drop(active);
            self.sink
                .emit(run, json!({"type":"waiting","reason":"queue"}))?;
            active = count.lock().unwrap();
        }
        while *active >= limit {
            if self.cancelled() {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            active = freed
                .wait_timeout(active, Duration::from_millis(100))
                .unwrap()
                .0;
        }
        *active += 1;
        Ok(Slot(self.engine.slots.clone()))
    }
    fn classify(&self, run: &str, task: &str) -> Result<u8> {
        let start = Instant::now();
        let log = |e| self.sink.emit(run, e);
        log(json!({"type":"classify_start"}))?;
        let engine = self.engine;
        if engine.config["cache_classification"] != false
            && let Some(level) = settings::known_level(&engine.home, task)
        {
            log(json!({"type":"classified","level":level,"cached":true,"tokens":0,"ms":0}))?;
            return Ok(level);
        }
        if engine.config["triage"] != false && simple(task) {
            log(json!({"type":"classified","level":1,"triaged":true,"tokens":0,"ms":0}))?;
            return Ok(1);
        }
        let prompt = format!("{}{task}", include_str!("../../rubrica.md"));
        let (mut level, mut spent, mut cached, mut classifier) = (None, None, 0, None);
        match engine.orchestrate(&prompt, self.cancel)? {
            Some((provider, Ok(reply))) => {
                classifier = Some(provider);
                level = protocol::level(&reply.text);
                (spent, cached) = (reply.tokens, reply.cached);
                if level.is_none() {
                    log(
                        json!({"type":"classify_failed","output":protocol::tail(&reply.text,1000),"error":protocol::tail(&reply.error,1000)}),
                    )?;
                }
            }
            Some((provider, Err(e))) => {
                classifier = Some(provider);
                log(json!({"type":"classify_failed","error":e.to_string()}))?;
            }
            None => log(json!({"type":"classify_failed","error":"orquestrador sem cota"}))?,
        }
        if let Some(level) = level
            && engine.config["cache_classification"] != false
        {
            settings::remember_level(&engine.home, task, level)?;
        }
        let level = level.unwrap_or(5);
        log(
            json!({"type":"classified","warrior":classifier,"level":level,"tokens":spent,"cache_tokens":cached,"ms":start.elapsed().as_millis()}),
        )?;
        Ok(level)
    }
    /// The relevant part of a graphify map saves the agent from exploring the project.
    fn project_map(&self, run: &Run) -> Result<String> {
        let cfg = &self.engine.config;
        let limit = cfg["graphify_max_chars"].as_u64().unwrap_or(2000) as usize;
        if cfg["graphify"] == false || limit == 0 || !run.work.root().join("graphify-out").is_dir()
        {
            return Ok(String::new());
        }
        let Ok(mut cmd) = cli::command("graphify") else {
            return Ok(String::new());
        };
        let query: String = run.task.chars().take(500).collect();
        cmd.current_dir(run.work.root()).args(["query", &query]);
        let found: String = match cli::run(cmd, vec![], Duration::from_secs(60), self.cancel) {
            Ok(out) if out.success => out.stdout.trim().chars().take(limit).collect(),
            _ => String::new(),
        };
        self.sink.emit(
            run.id,
            json!({"type":"context","source":"graphify","chars":found.chars().count()}),
        )?;
        Ok(if found.is_empty() {
            found
        } else {
            format!("MAPA DO PROJETO (graphify, trecho relevante):\n{found}\n\n")
        })
    }
    pub fn solve(&self, run: Run) -> Result<Outcome> {
        let start = Instant::now();
        let _slot = self.slot(run.id)?;
        let title: String = run.task.chars().take(2000).collect();
        self.sink.emit(run.id, json!({"type":"task","task":title,"cwd":self.folder,"root":self.project.root(),"parent":run.parent,"part":run.part,"follows":run.resume.map(|r|&r.0)}))?;
        let before = match run.work.snapshot() {
            Ok(tree) => Some(tree),
            Err(err) => {
                self.sink.emit(
                    run.id,
                    json!({"type":"snapshot_error","error":err.to_string()}),
                )?;
                None
            }
        };
        let mut out = Outcome::default();
        let result = self.climb(&run, &mut out);
        let out = match result {
            _ if self.cancelled() => out.stop("cancelled", ""),
            Ok((status, answer)) => out.stop(status, answer),
            Err(e) => out.stop("error", protocol::redact(&e.to_string())),
        };
        self.sink.emit(run.id, json!({"type":"run_end","status":out.status,"attempts":out.attempts,"tokens":out.spent,"final_level":(out.level>0).then_some(out.level),"ms":start.elapsed().as_millis(),"answer":out.answer}))?;
        if let Some(before) = before {
            match run
                .work
                .snapshot()
                .and_then(|after| run.work.changes(&before, &after))
            {
                Ok(rev) if !rev.files.is_empty() => self.sink.emit(run.id, rev.event())?,
                Err(e) => self.sink.emit(
                    run.id,
                    json!({"type":"snapshot_error","error":e.to_string()}),
                )?,
                _ => {}
            }
        }
        Ok(out)
    }
    fn climb(&self, run: &Run, out: &mut Outcome) -> Result<(&'static str, String)> {
        let engine = self.engine;
        let cfg = &engine.config;
        let log = |e| self.sink.emit(run.id, e);
        let mut level = match run.level {
            Some(v) => v,
            None => self.classify(run.id, run.task)?,
        };
        let auto = (run.level.is_none() || run.auto) && run.resume.is_none();
        // The level the task needed. Jumps caused by quota or crashes do not count.
        let first = level;
        let mut need = level;
        let mut handoff = String::new();
        let rules = settings::rules(&engine.home, cfg);
        let context = self.project_map(run)?;
        let check = cfg["verify_cmd"].as_str().unwrap_or("").trim();
        let timeout = engine.seconds("timeout_seconds", 1800);
        let baseline = if check.is_empty() {
            None
        } else {
            let report = verify::run(check, run.work, None, timeout, self.cancel)?;
            log(report.event("verify_baseline"))?;
            Some(report)
        };
        loop {
            if self.cancelled() {
                return Ok(("cancelled", String::new()));
            }
            let (guard, reason) = {
                let mut tiers = engine.tiers.lock().unwrap();
                engine.usage.lock().unwrap().apply(cfg, &mut tiers, now());
                let mut reason = None;
                if auto {
                    let Some(route) = routing::route(level, now(), &tiers) else {
                        return Ok(("quota", NO_QUOTA.into()));
                    };
                    if let Some(why) = route.reason {
                        reason = Some(json!({"reason":why,"origin":level}));
                    }
                    level = route.level;
                }
                let index = usize::from((level - 1) / 3);
                let until = tiers[index].paused_until;
                if until > now() {
                    drop(tiers);
                    log(
                        json!({"type":"skip","level":level,"warrior":cfg["tiers"][index]["warrior"],"until":until}),
                    )?;
                    let Some(next) = routing::next_level(level, true) else {
                        return Ok(("quota", NO_QUOTA.into()));
                    };
                    level = next;
                    continue;
                }
                tiers[index].active += 1;
                (
                    Reservation {
                        tiers: engine.tiers.clone(),
                        index,
                    },
                    reason,
                )
            };
            let tier = &cfg["tiers"][guard.index];
            let agent = &tier["agents"][usize::from((level - 1) % 3)];
            let name = agent["name"].as_str().ok_or("Agente inválido")?;
            let provider = tier["warrior"].as_str().ok_or("Provedor inválido")?;
            let spec = &cfg["warriors"][provider];
            let mut args = strings(&agent["args"])?;
            args.extend(strings(
                &spec["effort"][agent["effort"].as_str().unwrap_or("")],
            )?);
            let count = |s: &str| s.chars().count() as u64;
            let limits = limits(provider, self.permission, run.work.root());
            let mut prompt = format!("{rules}{context}{limits}{WORKER}{}{handoff}", run.task);
            let budget = cfg["prompt_max_chars"].as_u64().unwrap_or(0);
            let mut map = count(&context);
            if budget > 0 && count(&prompt) > budget {
                prompt = format!("{rules}{limits}{WORKER}{}{handoff}", run.task);
                map = 0;
                if count(&prompt) > budget {
                    return Ok(("blocked", "O pedido e as instruções excedem o limite de contexto. Divida a tarefa ou aumente o limite.".into()));
                }
            }
            out.level = level;
            out.attempts += 1;
            let mut event = json!({"type":"dispatch","attempt":out.attempts,"level":level,"tier":tier["name"],"agent":name,"role":run.role,"warrior":provider,"routing":reason,"manifest":{"permission":self.permission,"prompt_chars":count(&prompt),"limit":budget,"map_chars":map,"handoff_chars":count(&handoff),"verify":check}});
            log(event.clone())?;
            let session = run.resume.filter(|s| s.1 == provider).map(|s| s.2.as_str());
            let mcp = crate::mcp::Session::start(
                &engine.home,
                self.folder,
                run.work.root(),
                provider,
                self.permission,
            )?;
            args.extend_from_slice(&mcp.args);
            let call = Invocation {
                provider,
                spec,
                args: &args,
                permission: self.permission,
                session,
                cwd: run.work.root(),
                attachments: &self.attachments,
                timeout,
            };
            let start = Instant::now();
            let mut log_error = None;
            let result = call.invoke(&prompt, self.cancel, |e| {
                engine.usage.lock().unwrap().observe(&e, now());
                if let Err(err) = log(e) {
                    log_error = Some(err);
                }
            });
            drop(mcp);
            if let Some(e) = log_error {
                return Err(e);
            }
            let mut reply = match result {
                Ok(r) => r,
                Err(e) => Reply {
                    status: match e.kind() {
                        io::ErrorKind::PermissionDenied => "blocked",
                        io::ErrorKind::TimedOut => "timeout",
                        io::ErrorKind::NotFound => "missing",
                        io::ErrorKind::Interrupted => "cancelled",
                        _ => "error",
                    },
                    tokens: None,
                    cached: 0,
                    session: None,
                    text: String::new(),
                    error: e.to_string(),
                    version: None,
                },
            };
            if reply.status == "quota" {
                engine.pause(guard.index)?;
            }
            drop(guard);
            if let Some(base) = baseline.as_ref().filter(|_| reply.status == "ok") {
                let report = verify::run(check, run.work, Some(base), timeout, self.cancel)?;
                out.verified = report.ok;
                let mut verified = report.event("verify");
                verified["attempt"] = json!(out.attempts);
                log(verified)?;
                if !report.ok && report.inconclusive && check.contains("{junit}") {
                    (reply.status, reply.text) = ("blocked", report.log);
                } else if !report.ok
                    && (base.ok || !report.regressions.is_empty() || !report.missing.is_empty())
                {
                    let tests: Vec<_> = report
                        .regressions
                        .iter()
                        .chain(&report.missing)
                        .map(String::as_str)
                        .collect();
                    reply.status = "unverified";
                    reply.text = format!(
                        "A verificação '{check}' falhou: {}\n{}",
                        tests.join(", "),
                        report.log
                    );
                }
            }
            let status = reply.status;
            out.spent += reply.tokens.unwrap_or(0);
            let data = json!({"type":"result","version":reply.version,"status":status,"ok":status=="ok","session":reply.session,"tokens":reply.tokens,"cache_tokens":reply.cached,"output":protocol::tail(&reply.text,2000),"error":protocol::tail(&reply.error,1000),"ms":start.elapsed().as_millis()});
            event
                .as_object_mut()
                .unwrap()
                .extend(data.as_object().unwrap().clone());
            log(event)?;
            if status == "ok" {
                if run.level.is_none() && need != first && cfg["cache_classification"] != false {
                    settings::remember_level(&engine.home, run.task, need)?;
                }
                return Ok((status, reply.text));
            }
            let reason = protocol::tail(
                if reply.text.is_empty() {
                    &reply.error
                } else {
                    &reply.text
                },
                500,
            );
            if matches!(status, "blocked" | "cancelled") {
                let text = if reply.text.is_empty() {
                    &reply.error
                } else {
                    &reply.text
                };
                return Ok((status, protocol::question(text)));
            }
            let infra = matches!(status, "quota" | "auth" | "missing")
                || (status == "error" && reply.text.is_empty());
            let Some(next) = routing::next_level(level, infra) else {
                return Ok((status, reason.to_owned()));
            };
            if !infra {
                handoff =
                    format!("\n\nA tentativa anterior ({name}) não resolveu. Motivo: {reason}");
            }
            level = if status == "escalate" {
                next.max(protocol::requested(&reply.text).unwrap_or(0))
            } else {
                next
            };
            if !infra {
                need = level;
            }
        }
    }
}
