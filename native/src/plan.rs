//! Orchestration models, parallel plans and their recovery after an interruption.
use crate::{
    attach,
    engine::{Job, NO_QUOTA, Outcome, Request, Result, Run, new_id, now},
    protocol::tail,
    review::{Change, Shadow},
    store::Store,
    verify,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Condvar, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

const PLAN: &str = r#"
Em vez de um nível só: divida a TAREFA em no máximo {n} subtarefas autocontidas e dê o nível de cada uma pela escala acima. Se uma parte precisa do resultado de outra, ponha em "after" os números (1, 2...) das partes ANTERIORES de que ela depende; as sem "after" rodam em paralelo e não podem mexer nos mesmos arquivos. Se não fizer sentido dividir, devolva só a tarefa original com o nível dela. Em "done", diga em uma frase como saber que a parte ficou pronta (o que deve existir ou passar). Responda SOMENTE com JSON em uma linha: {"subtasks": [{"task": "...", "level": 1, "after": [], "done": "..."}]}

TAREFA:
"#;

#[derive(Clone, Debug, PartialEq)]
struct Part {
    task: String,
    level: Option<u8>,
    deps: Vec<usize>,
}
type Reply = (bool, String);

fn valid_level(v: &Value) -> Option<u8> {
    v.as_u64().filter(|n| (1..=9).contains(n)).map(|n| n as u8)
}
/// Parts may depend only on earlier ones, so the list order is always runnable.
fn parse(text: &str, limit: usize) -> Vec<Part> {
    let data: Value = text
        .find('{')
        .zip(text.rfind('}'))
        .and_then(|(a, b)| serde_json::from_str(text.get(a..=b)?).ok())
        .unwrap_or_default();
    let mut parts: Vec<Part> = Vec::new();
    let mut position = BTreeMap::new();
    for (k, item) in data["subtasks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let task = item.as_str().or(item["task"].as_str()).unwrap_or("").trim();
        if task.is_empty() || parts.len() == limit {
            continue;
        }
        let done = item["done"].as_str().unwrap_or("").trim();
        let deps: BTreeSet<usize> = item["after"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| position.get(&n.as_u64()?).copied())
            .collect();
        position.insert(k as u64 + 1, parts.len());
        parts.push(Part {
            task: if done.is_empty() {
                task.into()
            } else {
                format!("{task}\n\nPRONTO QUANDO: {done}")
            },
            level: valid_level(&item["level"]),
            deps: deps.into_iter().collect(),
        });
    }
    parts
}

/// Finished parts by index. A model step stores its whole receipt, a plan part only its answer.
type Done = BTreeMap<usize, Value>;
struct Saved {
    task: String,
    start: Value,
    planned: Value,
    done: Done,
    events: Vec<Value>,
}
/// Whether the interface can offer to continue a run.
pub fn resumable(db: &Store, id: &str) -> Result<bool> {
    Ok(saved(db, id)?.is_some())
}
fn saved(db: &Store, id: &str) -> Result<Option<Saved>> {
    let events = db.run(id)?;
    let last = |kind: &str| events.iter().rfind(|e| e["type"] == kind).cloned();
    let (Some(start), Some(planned), Some(end)) =
        (last("plan_start"), last("planned"), last("plan_end"))
    else {
        return Ok(None);
    };
    let steps = planned["steps"].is_array();
    if end["status"] == "ok" || (start["strategy"].is_string() && !steps) || db.resumed(id)? {
        return Ok(None);
    }
    let mut done = Done::new();
    for (key, value) in planned["reused"].as_object().into_iter().flatten() {
        done.insert(key.parse()?, value.clone());
    }
    if planned["receipts"] == true {
        for e in &events {
            let Some(part) = e["part"].as_u64() else {
                continue;
            };
            match e["type"].as_str() {
                Some("part_ready") if steps => {
                    done.insert(
                        part as usize,
                        json!({"answer":e["answer"],"base":e["base"],"verified":e["verified"]}),
                    );
                }
                Some("part_ready") => {
                    done.insert(part as usize, e["answer"].clone());
                }
                Some("step_skipped") => {
                    done.insert(part as usize, json!({"skipped":true}));
                }
                _ => {}
            }
        }
    } else {
        // Plans recorded before receipts existed: reuse only exact, unambiguous matches.
        let family = db.family(id, Path::new(start["cwd"].as_str().unwrap_or("")))?;
        let subs = planned["subtasks"].as_array().cloned().unwrap_or_default();
        for end in family
            .iter()
            .filter(|e| e["type"] == "run_end" && e["status"] == "ok")
        {
            let task = family
                .iter()
                .find(|e| e["type"] == "task" && e["run"] == end["run"])
                .and_then(|e| e["task"].as_str())
                .and_then(|t| t.split("\n\nJÁ FEITO ANTES (").next());
            let mut hits = subs.iter().enumerate().filter(|(_, s)| s.as_str() == task);
            if let (Some((i, _)), None) = (hits.next(), hits.next()) {
                done.insert(i, end["answer"].clone());
            }
        }
    }
    let task = planned["task"]
        .as_str()
        .or(start["task"].as_str())
        .unwrap_or("")
        .to_owned();
    Ok(Some(Saved {
        task,
        start,
        planned,
        done,
        events,
    }))
}
/// Compare every interrupted merge with the folder before anything runs again.
fn reconcile(project: &Shadow, saved: &mut Saved) -> Result<()> {
    let steps = saved.planned["steps"].is_array();
    let mut pending = vec![];
    for e in &saved.events {
        match e["type"].as_str() {
            Some("merge_pending") => pending.push(e),
            // In a model, only merges after the last receipt are uncertain.
            Some("part_ready" | "step_skipped") if steps => pending.clear(),
            _ => {}
        }
    }
    for mark in pending {
        let part = mark["part"].as_u64().unwrap_or(0) as usize;
        if !steps && saved.done.contains_key(&part) {
            continue;
        }
        let paths: BTreeSet<String> = serde_json::from_value(mark["files"].clone())?;
        let now = project.snapshot()?;
        let differs = |tree: &Value| -> Result<BTreeSet<String>> {
            let rev = project.changes(tree.as_str().unwrap_or(""), &now)?;
            let changed: BTreeSet<_> = rev.files.into_iter().map(|f| f.path).collect();
            Ok(&changed & &paths)
        };
        let after = differs(&mark["after"])?;
        let before = differs(&mark["before"])?;
        let clean = mark["conflicts"].as_array().is_none_or(Vec::is_empty);
        if after.is_empty() && (clean || steps) {
            if !steps {
                saved.done.insert(part, mark["answer"].clone());
            }
        } else if !before.is_empty() {
            let list = |label: &str, set: BTreeSet<String>| {
                (!set.is_empty()).then(|| {
                    format!(
                        "{label}: {}",
                        set.into_iter().collect::<Vec<_>>().join(", ")
                    )
                })
            };
            let detail: Vec<_> = [
                list("aplicados", &paths - &after),
                list("não aplicados", &paths - &before),
                list("editados depois", &after & &before),
            ]
            .into_iter()
            .flatten()
            .collect();
            return Err(format!("Integração incerta da parte {}; nada foi reaplicado. Confira os arquivos antes de retomar. {}", part + 1, detail.join("; ")).into());
        }
    }
    Ok(())
}

impl Job<'_, '_> {
    fn log(&self, run: &str, event: Value) -> Result<()> {
        self.sink.emit(run, event)
    }
    fn end(&self, run: &str, ok: bool, count: usize, answer: &str) -> Result<()> {
        let (status, answer) = if self.cancelled() {
            ("cancelled", "")
        } else if ok {
            ("ok", answer)
        } else {
            ("partial", answer)
        };
        self.log(
            run,
            json!({"type":"plan_end","status":status,"subtasks":count,"answer":tail(answer,6000)}),
        )
    }
    fn title(task: &str) -> String {
        task.chars().take(2000).collect()
    }

    pub(crate) fn strategy(&self, id: &str, task: &str, req: &Request) -> Result<()> {
        let cfg = &self.engine.config;
        let name = req
            .strategy
            .as_deref()
            .or(cfg["strategy"].as_str())
            .unwrap_or("hierarquia");
        let steps = cfg["strategies"][name]["steps"]
            .as_array()
            .filter(|s| !s.is_empty())
            .ok_or("Modelo de orquestração desconhecido")?;
        let first = &steps[0];
        if steps.len() == 1
            && first["role"].as_str().is_none_or(str::is_empty)
            && first["levels"].is_null()
        {
            self.solve(Run {
                level: req.level.or(valid_level(&first["level"])),
                ..self.run(id, task)
            })?;
            return Ok(());
        }
        let names: Vec<_> = steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                s["name"]
                    .as_str()
                    .map_or(format!("Etapa {}", i + 1), String::from)
            })
            .collect();
        let deps: Vec<Vec<usize>> = (0..steps.len())
            .map(|i| i.checked_sub(1).into_iter().collect())
            .collect();
        self.log(id, json!({"type":"plan_start","task":Self::title(task),"cwd":self.folder,"root":self.project.root(),"strategy":name,"draft":req.draft}))?;
        // Store the effective steps, so a later settings change cannot alter a resumed run.
        self.log(id, json!({"type":"planned","subtasks":names,"strategy":name,"tokens":0,"receipts":true,"steps":steps,"level":req.level,"task":task,"deps":deps}))?;
        self.steps(id, task, steps, req.level, &Done::new())
    }
    fn steps(
        &self,
        id: &str,
        task: &str,
        steps: &[Value],
        level: Option<u8>,
        done: &Done,
    ) -> Result<()> {
        let (mut previous, mut ok, mut base, mut verified) = (String::new(), true, level, false);
        for (i, step) in steps.iter().enumerate() {
            if let Some(receipt) = done.get(&i) {
                if receipt["skipped"] != true {
                    previous = receipt["answer"].as_str().unwrap_or("").into();
                    base = valid_level(&receipt["base"]).or(base);
                    verified = receipt["verified"] == true;
                }
                continue;
            }
            if step["skip_if_verified"] == true && verified {
                self.log(id, json!({"type":"step_skipped","part":i,"name":step["name"],"reason":"verify_cmd passou"}))?;
                continue;
            }
            let role = step["role"].as_str().unwrap_or("");
            let prompt = if role.is_empty() && previous.is_empty() {
                task.to_owned()
            } else {
                let mut text = format!("{role}\n\nTAREFA ORIGINAL:\n{task}");
                if !previous.is_empty() {
                    text.push_str("\n\nRESULTADO DA ETAPA ANTERIOR:\n");
                    text.push_str(tail(&previous, 3000));
                }
                text
            };
            let name = step["name"].as_str().unwrap_or("");
            if let Some(levels) = step["levels"].as_array() {
                // Several agents answer the same step. One success is enough.
                let parts: Vec<_> = levels
                    .iter()
                    .map(|v| Part {
                        task: prompt.clone(),
                        level: valid_level(v),
                        deps: vec![],
                    })
                    .collect();
                let results = self.parts(id, &parts, &Done::new(), Some((i, name)))?;
                ok = results.iter().any(|r| r.0);
                previous = results
                    .iter()
                    .enumerate()
                    .map(|(j, r)| format!("[Proposta {}]\n{}", j + 1, r.1))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                verified = false;
            } else {
                let own = valid_level(&step["level"]);
                let run = new_id();
                let out = self.solve(Run {
                    // A later "auto" step inherits the level that solved the first one.
                    level: level.filter(|_| i == 0).or(own).or(base),
                    parent: Some(id),
                    part: Some(i),
                    role: name,
                    ..self.run(&run, &prompt)
                })?;
                ok = out.ok();
                base = base.or((out.level > 0).then_some(out.level));
                verified = out.verified;
                previous = out.answer;
            }
            if !ok || self.cancelled() {
                break;
            }
            self.log(id, json!({"type":"part_ready","part":i,"answer":tail(&previous,6000),"base":base,"verified":verified,"tree":self.project.snapshot().ok()}))?;
        }
        self.end(id, ok, steps.len(), &previous)
    }

    pub(crate) fn plan(&self, id: &str, task: &str, draft: Option<&str>) -> Result<()> {
        self.log(id, json!({"type":"plan_start","task":Self::title(task),"cwd":self.folder,"root":self.project.root(),"draft":draft}))?;
        let limit = self.engine.config["plan_max_subtasks"]
            .as_u64()
            .unwrap_or(4) as usize;
        let scale = include_str!("../../rubrica.md");
        let scale = scale.split("Responda SOMENTE").next().unwrap_or(scale);
        let prompt = format!("{scale}{}{task}", PLAN.replace("{n}", &limit.to_string()));
        let start = Instant::now();
        let Some((provider, reply)) = self.engine.orchestrate(&prompt, self.cancel)? else {
            return self.log(
                id,
                json!({"type":"plan_end","status":"quota","subtasks":0,"answer":NO_QUOTA}),
            );
        };
        let (mut parts, tokens) = match reply {
            Ok(r) => (parse(&r.text, limit), r.tokens),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return self.log(id, json!({"type":"plan_end","status":"blocked","subtasks":0,"answer":e.to_string()}));
            }
            Err(_) => (vec![], None),
        };
        if parts.is_empty() {
            parts.push(Part {
                task: task.into(),
                level: None,
                deps: vec![],
            });
        }
        let (subs, levels, deps) = columns(&parts);
        self.log(id, json!({"type":"planned","warrior":provider,"receipts":true,"task":task,"subtasks":subs,"levels":levels,"deps":deps,"tokens":tokens,"ms":start.elapsed().as_millis()}))?;
        self.finish(id, &parts, &Done::new())
    }
    pub(crate) fn multi(&self, id: &str, task: &str, tasks: &[String]) -> Result<()> {
        self.log(id, json!({"type":"plan_start","task":Self::title(task),"cwd":self.folder,"root":self.project.root(),"strategy":"multi"}))?;
        self.log(id, json!({"type":"planned","subtasks":tasks,"tokens":0}))?;
        let parts: Vec<_> = tasks
            .iter()
            .map(|t| Part {
                task: t.clone(),
                level: None,
                deps: vec![],
            })
            .collect();
        self.finish(id, &parts, &Done::new())
    }
    fn finish(&self, id: &str, parts: &[Part], done: &Done) -> Result<()> {
        let results = self.parts(id, parts, done, None)?;
        let mut ok = results.iter().all(|r| r.0);
        if ok && parts.len() > 1 && !self.cancelled() {
            ok = self.verify_integrated(id)?;
        }
        let answer = parts
            .iter()
            .zip(&results)
            .enumerate()
            .map(|(i, (p, r))| format!("[{}] {}\n{}", i + 1, p.task, r.1))
            .collect::<Vec<_>>()
            .join("\n\n");
        self.end(id, ok, parts.len(), &answer)
    }
    fn verify_integrated(&self, id: &str) -> Result<bool> {
        let cfg = &self.engine.config;
        let check = cfg["verify_cmd"].as_str().unwrap_or("").trim();
        if check.is_empty() {
            return Ok(true);
        }
        let timeout = Duration::from_secs(cfg["timeout_seconds"].as_u64().unwrap_or(1800));
        let report = verify::run(check, self.project, None, timeout, self.cancel)?;
        let mut event = report.event("verify");
        event["integrated"] = json!(true);
        self.log(id, event)?;
        Ok(report.ok)
    }

    /// Run every part, up to max_parallel at a time. `step` groups the proposals of one model step.
    fn parts(
        &self,
        id: &str,
        parts: &[Part],
        ready: &Done,
        step: Option<(usize, &str)>,
    ) -> Result<Vec<Reply>> {
        let limit = self.engine.config["max_parallel"].as_u64().unwrap_or(3) as usize;
        let results: Mutex<Vec<Option<Reply>>> = Mutex::new(vec![None; parts.len()]);
        let finished = Condvar::new();
        let next = std::sync::atomic::AtomicUsize::new(0);
        // Only one part at a time may touch the real folder.
        let writer = Mutex::new(());
        std::thread::scope(|scope| {
            for _ in 0..limit.min(parts.len()) {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(part) = parts.get(i) else { break };
                        let run = || -> Result<Reply> {
                            if let Some(answer) = ready.get(&i) {
                                return Ok((true, answer.as_str().unwrap_or("").into()));
                            }
                            // Dependencies come earlier in the list, so they are already running.
                            let mut earlier = vec![];
                            for &j in &part.deps {
                                let mut all = results.lock().unwrap();
                                while all[j].is_none() {
                                    all = finished.wait(all).unwrap();
                                }
                                earlier.push((j, all[j].clone().unwrap()));
                            }
                            if earlier.iter().any(|(_, r)| !r.0) {
                                return Ok((false, "não rodou: uma parte de que ela depende falhou".into()));
                            }
                            let mut task = part.task.clone();
                            if !earlier.is_empty() {
                                task.push_str("\n\nJÁ FEITO ANTES (esta parte depende disso):\n");
                                let notes: Vec<_> = earlier
                                    .iter()
                                    .map(|(j, r)| format!("[{}] {}\n{}", j + 1, parts[*j].task, tail(&r.1, 1500)))
                                    .collect();
                                task.push_str(&notes.join("\n\n"));
                            }
                            let reply = self.part(id, parts, i, &task, step, &writer)?;
                            if reply.0 && step.is_none() && !self.cancelled() {
                                self.log(id, json!({"type":"part_ready","part":i,"answer":tail(&reply.1,6000)}))?;
                            }
                            Ok(reply)
                        };
                        // Dependents wait for a result, so even a panic must leave one.
                        let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
                            .unwrap_or_else(|_| Err("falha interna".into()))
                            .unwrap_or_else(|e| (false, format!("erro interno: {e}")));
                        results.lock().unwrap()[i] = Some(reply);
                        finished.notify_all();
                    }
                });
            }
        });
        Ok(results
            .into_inner()
            .unwrap()
            .into_iter()
            .map(Option::unwrap)
            .collect())
    }
    fn part(
        &self,
        id: &str,
        parts: &[Part],
        i: usize,
        task: &str,
        step: Option<(usize, &str)>,
        writer: &Mutex<()>,
    ) -> Result<Reply> {
        let child = new_id();
        let run = Run {
            level: parts[i].level,
            parent: Some(id),
            part: Some(step.map_or(i, |s| s.0)),
            role: step.map_or("", |s| s.1),
            auto: step.is_none(),
            ..self.run(&child, task)
        };
        let reply = |out: Outcome| (out.ok(), out.answer);
        if parts.len() == 1 {
            return Ok(reply(self.solve(run)?));
        }
        let copy = {
            let _guard = writer.lock().unwrap();
            self.project.checkout()
        };
        let copy = match copy {
            Ok(copy) => copy,
            Err(e) => {
                // Without an isolated copy the parts take turns in the real folder.
                self.log(id, json!({"type":"snapshot_error","error":e.to_string()}))?;
                let _guard = writer.lock().unwrap();
                return Ok(reply(self.solve(run)?));
            }
        };
        let (ok, answer) = reply(self.solve(Run {
            work: &copy.shadow,
            ..run
        })?);
        // A failed part never reaches the project, like a branch that is not merged.
        if !ok || self.cancelled() {
            return Ok((ok, answer));
        }
        let mine = copy.shadow.snapshot()?;
        if mine == copy.base {
            return Ok((ok, answer));
        }
        let _guard = match writer.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                self.log(id, json!({"type":"waiting","reason":"merge"}))?;
                writer.lock().unwrap()
            }
        };
        if self.cancelled() {
            return Ok((false, "cancelada".into()));
        }
        let merge = self.project.merge(&copy.base, &mine)?;
        let paths = |files: &[Change]| files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        let files = paths(&merge.revision.files);
        if self.project.snapshot()? != merge.revision.before {
            return Err("A pasta mudou durante a integração. Confira as alterações.".into());
        }
        self.log(id, json!({"type":"merge_pending","part":i,"before":merge.revision.before,"after":merge.revision.after,"files":files,"conflicts":merge.conflicts,"answer":tail(&answer,6000)}))?;
        self.project.apply(&merge)?;
        self.log(
            id,
            json!({"type":"merge","part":i+1,"files":files,"conflicts":merge.conflicts}),
        )?;
        if merge.conflicts.is_empty() {
            return Ok((ok, answer));
        }
        self.untangle(id, parts, i, answer, &merge.conflicts)
    }
    fn untangle(
        &self,
        id: &str,
        parts: &[Part],
        i: usize,
        answer: String,
        conflicts: &[String],
    ) -> Result<Reply> {
        let team: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(j, p)| {
                format!(
                    "[{}] {}",
                    j + 1,
                    p.task.chars().take(300).collect::<String>()
                )
            })
            .collect();
        let task = format!(
            "CONFLITO DE MERGE: duas partes da equipe mudaram os mesmos trechos e os arquivos abaixo estão com marcadores <<<<<<< ======= >>>>>>>. Resolva cada conflito mantendo a intenção das duas partes, tire todos os marcadores e não mude mais nada.\n\nPartes:\n{}\n\nArquivos em conflito:\n- {}",
            team.join("\n"),
            conflicts.join("\n- ")
        );
        let child = new_id();
        let fix = self.solve(Run {
            parent: Some(id),
            part: Some(i),
            ..self.run(&child, &task)
        })?;
        // An unreadable file (for example, deleted on one side) has no markers left.
        let left: Vec<_> = conflicts
            .iter()
            .filter(|c| {
                std::fs::read(self.project.root().join(c))
                    .is_ok_and(|d| d.windows(7).any(|w| w == b"<<<<<<<"))
            })
            .collect();
        let ok = fix.ok() && left.is_empty();
        self.log(id, json!({"type":"merged","part":i+1,"ok":ok,"left":left}))?;
        if ok {
            return Ok((true, answer));
        }
        let files: Vec<&str> = if left.is_empty() {
            conflicts.iter().map(String::as_str).collect()
        } else {
            left.into_iter().map(String::as_str).collect()
        };
        Ok((
            false,
            format!(
                "{answer}\n\nConflito de merge sem solução em: {}. {}",
                files.join(", "),
                tail(&fix.answer, 300)
            ),
        ))
    }

    /// The project lock is held here, so two requests cannot reserve the same continuation.
    pub(crate) fn resume(&mut self, id: &str, old: &str) -> Result<()> {
        let mut saved = self
            .sink
            .read(|db| saved(db, old))?
            .ok_or("Este plano não pode ser retomado")?;
        let cwd = saved.start["cwd"].as_str().unwrap_or("").to_owned();
        if dunce::canonicalize(&cwd)? != self.project.root() {
            return Err("O plano pertence a outro projeto".into());
        }
        if let Some(draft) = saved.start["draft"].as_str() {
            self.attachments = attach::folder(&self.engine.home, self.folder, draft)?;
        }
        reconcile(self.project, &mut saved)?;
        let Saved {
            task,
            start,
            mut planned,
            done,
            ..
        } = saved;
        let mut head = json!({"type":"plan_start","task":Self::title(&task),"cwd":cwd,"root":self.project.root(),"resumed":old,"draft":start["draft"]});
        if planned["steps"].is_array() {
            head["strategy"] = start["strategy"].clone();
        }
        planned["task"] = json!(task);
        planned["receipts"] = json!(true);
        planned["tokens"] = json!(0);
        planned["ms"] = json!(0);
        planned["reused"] = json!(
            done.iter()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect::<serde_json::Map<_, _>>()
        );
        let mut events = [head, planned.clone()];
        for e in &mut events {
            e["run"] = json!(id);
            e["v"] = json!(1);
            e["ts"] = json!(now());
        }
        self.sink.all(&events)?;
        if let Some(steps) = planned["steps"].as_array() {
            return self.steps(id, &task, steps, valid_level(&planned["level"]), &done);
        }
        let parts = planned["subtasks"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, sub)| Part {
                task: sub.as_str().unwrap_or("").into(),
                level: valid_level(&planned["levels"][i]),
                deps: planned["deps"][i]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .map(|n| n as usize)
                    .filter(|n| *n < i)
                    .collect(),
            })
            .collect::<Vec<_>>();
        self.finish(id, &parts, &done)
    }
}
type Columns<'a> = (Vec<&'a str>, Vec<Option<u8>>, Vec<&'a [usize]>);
fn columns(parts: &[Part]) -> Columns<'_> {
    (
        parts.iter().map(|p| p.task.as_str()).collect(),
        parts.iter().map(|p| p.level).collect(),
        parts.iter().map(|p| p.deps.as_slice()).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subtasks_depend_only_on_earlier_parts() {
        let text = r#"plano: {"subtasks":["A",{"task":" "},{"task":"C","level":12,"after":[1,2,3,9]},{"task":"D","level":4,"after":[3],"done":"passa"},"E"]} fim"#;
        let parts = parse(text, 3);
        assert_eq!(parts.len(), 3);
        assert_eq!((parts[1].level, &parts[1].deps[..]), (None, &[0][..]));
        assert_eq!((parts[2].level, &parts[2].deps[..]), (Some(4), &[1][..]));
        assert!(parts[2].task.ends_with("PRONTO QUANDO: passa"));
        assert!(parse("} sem json {", 3).is_empty());
    }
}
