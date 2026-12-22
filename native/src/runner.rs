//! One active request per project, several projects at a time, surviving a restart.
use crate::{
    engine::{Engine, Mode, Request, Result, new_id, now},
    store::Store,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    pending: VecDeque<(String, Request)>,
    active: HashMap<String, (PathBuf, Arc<AtomicBool>)>,
    listeners: Vec<mpsc::Sender<Value>>,
    closing: bool,
}
struct Inner {
    engine: Mutex<Engine>,
    state: Mutex<State>,
    wake: Box<dyn Fn() + Send + Sync>,
    _profile: File,
}
#[derive(Clone)]
pub struct Runner(Arc<Inner>);

impl Runner {
    /// Takes the profile, closes interrupted runs and queues requests that never started.
    pub fn open(engine: Engine, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let mut db = Store::open(&engine.home)?;
        let profile = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(engine.home.join("neural.lock"))?;
        profile
            .try_lock()
            .map_err(|_| "O Neural já está aberto com este perfil")?;
        db.close_orphans(now())?;
        let mut state = State::default();
        for (run, payload) in db.queued()? {
            match serde_json::from_str(&payload) {
                Ok(request) => state.pending.push_back((run, request)),
                Err(_) => db.dequeue(&run)?,
            }
        }
        let runner = Self(Arc::new(Inner {
            engine: Mutex::new(engine),
            state: Mutex::new(state),
            wake: Box::new(wake),
            _profile: profile,
        }));
        runner.next();
        Ok(runner)
    }
    pub fn engine(&self) -> Engine {
        self.0.engine.lock().unwrap().clone()
    }
    pub fn configure(&self, config: Value) {
        let mut engine = self.0.engine.lock().unwrap();
        *engine = engine.with_config(config);
    }
    pub fn listen(&self) -> mpsc::Receiver<Value> {
        let (tx, rx) = mpsc::channel();
        self.0.state.lock().unwrap().listeners.push(tx);
        rx
    }
    fn send(&self, event: &Value) {
        let mut state = self.0.state.lock().unwrap();
        state.listeners.retain(|l| l.send(event.clone()).is_ok());
        drop(state);
        (self.0.wake)();
    }
    pub fn submit(&self, request: Request) -> Result<String> {
        let id = new_id();
        let mode = match &request.mode {
            Mode::Single => "single",
            Mode::Plan => "plan",
            Mode::Multi => "multi",
            Mode::Resume(_) => "resume",
        };
        let title: String = request.task.chars().take(2000).collect();
        let event = json!({"v":1,"ts":now(),"type":"queued","run":id,"cwd":request.folder,"mode":mode,"task":title,"follows":request.resume.as_ref().map(|r|&r.0)});
        Store::open(&self.engine().home)?.enqueue(&serde_json::to_string(&request)?, &event)?;
        self.0
            .state
            .lock()
            .unwrap()
            .pending
            .push_back((id.clone(), request));
        self.send(&event);
        self.next();
        Ok(id)
    }
    fn next(&self) {
        let engine = self.engine();
        let limit = engine.config["max_parallel"].as_u64().unwrap_or(3) as usize;
        let mut state = self.0.state.lock().unwrap();
        while !state.closing && state.active.len() < limit {
            let free = |folder: &Path| !state.active.values().any(|a| a.0 == folder);
            let Some(i) = state.pending.iter().position(|p| free(&p.1.folder)) else {
                break;
            };
            let (id, request) = state.pending.remove(i).unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            state
                .active
                .insert(id.clone(), (request.folder.clone(), cancel.clone()));
            let (runner, engine) = (self.clone(), engine.clone());
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    engine.execute_as(&id, &request, &cancel, |e| runner.send(&e))
                }))
                .unwrap_or_else(|_| Err("A execução falhou por um erro interno".into()));
                {
                    let mut state = runner.0.state.lock().unwrap();
                    state.active.remove(&id);
                    // Give the other projects a turn before this one's next request.
                    let (mine, mut rest): (VecDeque<_>, VecDeque<_>) = state
                        .pending
                        .drain(..)
                        .partition(|p| p.1.folder == request.folder);
                    rest.extend(mine);
                    state.pending = rest;
                }
                if let Err(e) = result {
                    runner.send(&json!({"type":"ui_error","run":id,"error":e.to_string()}));
                }
                runner.send(&json!({"type":"idle","run":id}));
                runner.next();
            });
        }
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        let mut state = self.0.state.lock().unwrap();
        if let Some((_, flag)) = state.active.get(id) {
            flag.store(true, Ordering::Relaxed);
            return Ok(());
        }
        let Some(i) = state.pending.iter().position(|p| p.0 == id) else {
            return Ok(());
        };
        state.pending.remove(i);
        drop(state);
        let event = json!({"v":1,"ts":now(),"type":"run_end","run":id,"status":"cancelled","attempts":0,"tokens":0,"final_level":null,"ms":0,"answer":""});
        Store::open(&self.engine().home)?.append(&event)?;
        self.send(&event);
        Ok(())
    }
    pub fn active(&self) -> Vec<(String, PathBuf)> {
        let state = self.0.state.lock().unwrap();
        state
            .active
            .iter()
            .map(|(id, a)| (id.clone(), a.0.clone()))
            .collect()
    }
    /// Waiting requests of one project: run and task.
    pub fn waiting(&self, folder: &Path) -> Vec<(String, String)> {
        let state = self.0.state.lock().unwrap();
        state
            .pending
            .iter()
            .filter(|p| p.1.folder == folder)
            .map(|p| (p.0.clone(), p.1.task.clone()))
            .collect()
    }
    /// Stop the agents and keep waiting requests for the next start.
    pub fn close(&self) {
        let mut state = self.0.state.lock().unwrap();
        state.closing = true;
        for (_, flag) in state.active.values() {
            flag.store(true, Ordering::Relaxed);
        }
        drop(state);
        let start = Instant::now();
        while !self.active().is_empty() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}
