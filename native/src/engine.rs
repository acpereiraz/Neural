use crate::{
    invoke::{Invocation, strings},
    protocol::{self, Reply},
    routing::{self, Tier},
    store::Store,
};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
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
static SIMPLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\W*(liste|listar|list|mostre|mostrar|show|qual|quais|what|which|o que|explique|explain|renomeie|rename|conte|count|encontre|find|procure|search|leia|read|resuma|summari[sz]e|traduza|translate|responda|answer|rode|run|execute|verifique|check|onde|where|como|how|diga|say|imprima|print)\b").unwrap()
});
static HARD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)refator|refactor|arquitet|architect|bug|erro|error|falh|fail|segur|secur|test|migr|deploy|banco|database|autentic|auth|perform|otimiz|optimi|concorr|race|deadlock|todo o projeto|whole project|implement|crie|create|build|\x60{3}|corrij|conserte|\bfix|quebr|broken|errad|wrong|por ?qu[eê]|\bwhy\b|vulnerab|design|leak|vazament|thread|async|paralel|reescrev|rewrite|inteir|entire|todos os arquivos|all files").unwrap()
});
fn simple(task: &str) -> bool {
    let t = task.trim();
    t.chars().count() <= 160 && !t.contains('\n') && SIMPLE.is_match(t) && !HARD.is_match(t)
}
#[derive(Clone)]
pub struct Engine {
    pub config: Arc<Value>,
    pub home: PathBuf,
    pub usage: Arc<Mutex<crate::usage::Book>>,
    pub tiers: Arc<Mutex<[Tier; 3]>>,
}
pub struct Request {
    pub task: String,
    pub folder: PathBuf,
    pub level: Option<u8>,
    pub permission: String,
    pub resume: Option<(String, String, String)>,
}
struct Log<'a> {
    db: Store,
    id: String,
    send: &'a mut dyn FnMut(Value),
}
impl Log<'_> {
    fn emit(&mut self, mut event: Value) -> Result<()> {
        event["v"] = json!(1);
        event["ts"] = json!(now());
        event["run"] = json!(self.id);
        self.db.append(&event)?;
        (self.send)(event);
        Ok(())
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

impl Engine {
    pub fn new(home: PathBuf, config: Value) -> Self {
        Self {
            home,
            config: Arc::new(config),
            tiers: Arc::default(),
            usage: Arc::default(),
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
    fn pause(&self, i: usize) {
        self.tiers.lock().unwrap()[i].paused_until = now()
            + self.config["quota_cooldown_minutes"]
                .as_f64()
                .unwrap_or(30.)
                * 60.;
    }
    fn classify(&self, task: &str, cancel: &AtomicBool, log: &mut Log) -> Result<u8> {
        log.emit(json!({"type":"classify_start"}))?;
        let cfg = &self.config;
        if cfg["triage"] != false && simple(task) {
            log.emit(json!({"type":"classified","level":1,"triaged":true,"tokens":0,"ms":0}))?;
            return Ok(1);
        }
        let orch = &cfg["orchestrator"];
        let tiers = cfg["tiers"].as_array().ok_or("Níveis ausentes")?;
        let index = tiers
            .iter()
            .position(|t| t["warrior"] == orch["warrior"])
            .ok_or("Orquestrador desconhecido")?;
        let snapshot = self.preview(now()).tiers;
        let start = Instant::now();
        let mut level = None;
        let mut spent = None;
        let mut classifier = None;
        if snapshot[index].paused_until <= now()
            && let Some(route) = routing::route(1 + index as u8 * 3, now(), &snapshot)
        {
            let selected = (route.level - 1) as usize / 3;
            let tier = &tiers[selected];
            let provider = tier["warrior"].as_str().ok_or("Provedor inválido")?;
            classifier = Some(provider);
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
                timeout: Duration::from_secs(
                    cfg["classify_timeout_seconds"].as_u64().unwrap_or(120),
                ),
            };
            let prompt = format!("{}{task}", include_str!("../../rubrica.md"));
            match call.invoke(&prompt, cancel, |_| {}) {
                Ok(reply) => {
                    level = protocol::level(&reply.text);
                    spent = reply.tokens;
                    if level.is_none() && reply.status == "quota" {
                        self.pause(selected);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e.into()),
                Err(e) => log.emit(json!({"type":"classify_failed","error":e.to_string()}))?,
            }
        }
        let level = level.unwrap_or(5);
        log.emit(json!({"type":"classified","warrior":classifier,"level":level,"tokens":spent,"ms":start.elapsed().as_millis()}))?;
        Ok(level)
    }

    pub fn execute(
        &self,
        request: &Request,
        cancel: &AtomicBool,
        mut emit: impl FnMut(Value),
    ) -> Result<()> {
        if !request.folder.is_dir()
            || request.task.trim().is_empty()
            || request.level.is_some_and(|v| !(1..=9).contains(&v))
        {
            return Err("Pasta, tarefa ou nível inválido".into());
        }
        let mut log = Log {
            db: Store::open(&self.home)?,
            id: uuid::Uuid::new_v4().simple().to_string(),
            send: &mut emit,
        };
        let start = Instant::now();
        let shadow = crate::review::Shadow::new(&self.home, &request.folder)?;
        let _lock = shadow.lock(cancel)?;
        let root = dunce::canonicalize(&request.folder)?;
        log.emit(json!({"type":"task","task":request.task,"cwd":request.folder,"root":root,"follows":request.resume.as_ref().map(|r|&r.0)}))?;
        let before = match shadow.snapshot() {
            Ok(tree) => Some(tree),
            Err(err) => {
                log.emit(json!({"type":"snapshot_error","error":err.to_string()}))?;
                None
            }
        };
        let mut totals = Totals::default();
        let (status, answer) = match self.solve(request, cancel, &mut log, &mut totals) {
            _ if cancel.load(Ordering::Relaxed) => ("cancelled", String::new()),
            Ok(outcome) => outcome,
            Err(e) => ("error", protocol::redact(&e.to_string())),
        };
        log.emit(json!({"type":"run_end","status":status,"attempts":totals.attempts,"tokens":totals.spent,"final_level":totals.level,"ms":start.elapsed().as_millis(),"answer":answer}))?;
        if let Some(before) = before {
            match shadow
                .snapshot()
                .and_then(|after| shadow.changes(&before, &after))
            {
                Ok(rev) if !rev.files.is_empty() => log.emit(rev.event())?,
                Err(e) => log.emit(json!({"type":"snapshot_error","error":e.to_string()}))?,
                _ => {}
            }
        }
        Ok(())
    }
    fn solve(
        &self,
        req: &Request,
        cancel: &AtomicBool,
        log: &mut Log,
        totals: &mut Totals,
    ) -> Result<(&'static str, String)> {
        let cfg = &self.config;
        let mut level = match req.level {
            Some(v) => v,
            None => self.classify(&req.task, cancel, log)?,
        };
        let mut handoff = String::new();
        let skill = include_str!("../../skills/neural-core/SKILL.md").replace("\r\n", "\n");
        let rules = if cfg["skills"]
            .as_array()
            .is_some_and(|s| s.iter().any(|n| n == "neural-core"))
        {
            format!(
                "REGRAS DA EQUIPE:\n{}\n\n",
                skill
                    .split_once("\n---\n")
                    .map_or(skill.as_str(), |s| s.1)
                    .trim()
            )
        } else {
            String::new()
        };
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Ok(("cancelled", String::new()));
            }
            let (guard, reason) = {
                let mut tiers = self.tiers.lock().unwrap();
                self.usage.lock().unwrap().apply(cfg, &mut tiers, now());
                let mut reason = None;
                if req.level.is_none() && req.resume.is_none() {
                    let Some(route) = routing::route(level, now(), &tiers) else {
                        return Ok((
                            "quota",
                            "Todas as IAs restantes estão sem cota no momento.".into(),
                        ));
                    };
                    if let Some(why) = route.reason {
                        reason = Some(json!({"reason":why,"origin":level}));
                    }
                    level = route.level;
                }
                let index = usize::from((level - 1) / 3);
                if tiers[index].paused_until > now() {
                    let Some(next) = routing::next_level(level, true) else {
                        return Ok(("quota", "Limite atingido".into()));
                    };
                    level = next;
                    continue;
                }
                tiers[index].active += 1;
                (
                    Reservation {
                        tiers: self.tiers.clone(),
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
            let prompt = format!("{rules}{WORKER}{}{handoff}", req.task);
            let budget = cfg["prompt_max_chars"].as_u64().unwrap_or(0);
            if budget > 0 && prompt.chars().count() as u64 > budget {
                return Ok(("blocked", "O prompt excede o limite configurado.".into()));
            }
            totals.level = level;
            totals.attempts += 1;
            let mut event = json!({"type":"dispatch","attempt":totals.attempts,"level":level,"tier":tier["name"],"agent":name,"warrior":provider,"routing":reason,"manifest":{"permission":req.permission,"prompt_chars":prompt.chars().count()}});
            log.emit(event.clone())?;
            let session = req
                .resume
                .as_ref()
                .filter(|s| s.1 == provider)
                .map(|s| s.2.as_str());
            let mcp = crate::mcp::Session::start(
                &self.home,
                &req.folder,
                &req.folder,
                provider,
                &req.permission,
            )?;
            args.extend_from_slice(&mcp.args);
            let call = Invocation {
                provider,
                spec,
                args: &args,
                permission: &req.permission,
                session,
                cwd: &req.folder,
                attachments: &self.home.join("attachments/empty"),
                timeout: Duration::from_secs(cfg["timeout_seconds"].as_u64().unwrap_or(1800)),
            };
            let start = Instant::now();
            let mut log_error = None;
            let result = call.invoke(&prompt, cancel, |e| {
                self.usage.lock().unwrap().observe(&e, now());
                if let Err(err) = log.emit(e) {
                    log_error = Some(err);
                }
            });
            drop(mcp);
            if let Some(e) = log_error {
                return Err(e);
            }
            let reply = match result {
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
                },
            };
            let status = reply.status;
            if status == "quota" {
                self.pause(guard.index);
            }
            drop(guard);
            totals.spent += reply.tokens.unwrap_or(0);
            let data = json!({"type":"result","status":status,"ok":status=="ok","session":reply.session,"tokens":reply.tokens,"cache_tokens":reply.cached,"output":protocol::tail(&reply.text,2000),"error":protocol::tail(&reply.error,1000),"ms":start.elapsed().as_millis()});
            event
                .as_object_mut()
                .unwrap()
                .extend(data.as_object().unwrap().clone());
            log.emit(event)?;
            if status == "ok" {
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
                return Ok((
                    status,
                    reason.trim_start_matches("BLOQUEADO:").trim().to_owned(),
                ));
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
        }
    }
}
#[derive(Default)]
struct Totals {
    attempts: u32,
    spent: u64,
    level: u8,
}
