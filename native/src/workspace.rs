use super::{ACCENT, BG, GREEN, MUTED};
use crate::review_panel::ReviewPanel;
use eframe::egui::{self, Color32, RichText};
use neural::{
    cli,
    engine::{Engine, Request, Result},
    store::Store,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

struct Work {
    rx: mpsc::Receiver<Value>,
    cancel: Arc<AtomicBool>,
    worker: thread::JoinHandle<Result<()>>,
}
impl Drop for Work {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub struct Workspace {
    engine: Engine,
    db: Store,
    folder: PathBuf,
    history: Vec<Value>,
    selected: String,
    events: Vec<Value>,
    prompt: String,
    level: Option<u8>,
    permission: String,
    work: Option<Work>,
    error: String,
    brain: crate::brain_view::Brain,
    show_brain: bool,
    terminal: bool,
    monitor: crate::terminal::Terminal,
    review: Option<ReviewPanel>,
}
fn text<'a>(e: &'a Value, k: &str) -> &'a str {
    e[k].as_str().unwrap_or("")
}
fn agent(cfg: &Value, n: u8) -> &str {
    let i = usize::from(n - 1);
    text(&cfg["tiers"][i / 3]["agents"][i % 3], "name")
}
pub fn home() -> PathBuf {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Neural Rust Preview")
}
impl Workspace {
    pub fn open(folder: PathBuf, profile: PathBuf) -> Result<Self> {
        if !folder.is_dir() {
            return Err("Pasta indisponível".into());
        }
        let folder = dunce::canonicalize(folder)?;
        let db = Store::open(&profile)?;
        let history = db.history(&folder)?;
        let engine = Engine::new(profile, cli::defaults());
        Ok(Self {
            engine,
            db,
            folder,
            history,
            selected: String::new(),
            events: vec![],
            prompt: String::new(),
            level: None,
            permission: "plan".into(),
            work: None,
            error: String::new(),
            brain: Default::default(),
            show_brain: false,
            terminal: false,
            monitor: Default::default(),
            review: None,
        })
    }
    pub fn open_terminal(&mut self) {
        self.terminal = true;
        self.show_brain = false;
        self.monitor.load(&self.engine.home, &self.folder, &self.db);
    }
    pub fn open_brain(&mut self, all: bool) {
        self.show_brain = true;
        self.brain.set_full(all);
    }
    pub fn open_recent(&mut self) -> Result<()> {
        if let Some(task) = self.history.first() {
            self.select(text(task, "run").to_owned())?;
        }
        Ok(())
    }
    fn select(&mut self, run: String) -> Result<()> {
        let mut events = Vec::new();
        let mut ids = vec![];
        let mut id = run.clone();
        while !id.is_empty() && !ids.contains(&id) {
            let Some(task) = self.history.iter().find(|e| text(e, "run") == id) else {
                break;
            };
            ids.push(id);
            id = text(task, "follows").into();
        }
        for id in ids.iter().rev() {
            if self
                .history
                .iter()
                .any(|h| h["run"] == *id && h["type"] == "plan_start")
            {
                events.extend(self.db.family(id, &self.folder)?);
            } else {
                events.extend(self.db.run(id)?);
            }
        }
        self.brain.invalidate();
        self.selected = run;
        self.events = events;
        self.review = None;
        if let Some(event) = self.events.iter().rev().find(|e| e["type"] == "changes") {
            self.review = Some(ReviewPanel::open(
                event,
                self.folder.clone(),
                self.engine.home.clone(),
            )?);
        }
        self.error.clear();
        self.prompt.clear();
        self.level = None;
        Ok(())
    }
    fn continuation(&self) -> Option<(u8, String, String)> {
        let e = self
            .events
            .iter()
            .rev()
            .take_while(|e| e["type"] != "task")
            .find(|e| {
                e["type"] == "result"
                    && matches!(text(e, "status"), "ok" | "blocked")
                    && e["session"].is_string()
            })?;
        Some((
            e["level"].as_u64()?.try_into().ok()?,
            text(e, "warrior").into(),
            text(e, "session").into(),
        ))
    }
    fn send(&mut self, ctx: &egui::Context) {
        if self.busy() || self.prompt.trim().is_empty() {
            return;
        }
        let resume = self
            .continuation()
            .filter(|(lv, _, _)| self.level.is_none_or(|n| n == *lv));
        if !self.selected.is_empty() && resume.is_none() {
            self.events.clear();
            self.review = None;
            self.selected.clear();
        }
        let req = Request {
            task: std::mem::take(&mut self.prompt),
            folder: self.folder.clone(),
            level: self.level.or_else(|| resume.as_ref().map(|r| r.0)),
            permission: self.permission.clone(),
            resume: resume.map(|(_, provider, id)| (self.selected.clone(), provider, id)),
            ..Default::default()
        };
        let engine = self.engine.clone();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let ctx = ctx.clone();
        let worker = thread::spawn(move || {
            let result = engine.execute(&req, &flag, |event| {
                let _ = tx.send(event);
                ctx.request_repaint();
            });
            if let Err(e) = &result {
                let _ = tx.send(json!({"type":"ui_error","error":e.to_string()}));
            }
            ctx.request_repaint();
            result
        });
        self.error.clear();
        self.work = Some(Work { rx, worker, cancel });
    }
    pub fn busy(&self) -> bool {
        self.work.is_some() || self.review.as_ref().is_some_and(ReviewPanel::busy)
    }
    pub fn cancel(&self) {
        if let Some(w) = &self.work {
            w.cancel.store(true, Ordering::Relaxed);
        }
    }
    fn tick(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.work else { return };
        let finished = w.worker.is_finished();
        for e in w.rx.try_iter() {
            if e["type"] == "ui_error" {
                self.error = text(&e, "error").into();
                continue;
            }
            if e["type"] == "task" {
                self.selected = text(&e, "run").into();
                self.history.insert(0, e.clone());
            }
            if e["type"] == "changes" {
                match ReviewPanel::open(&e, self.folder.clone(), self.engine.home.clone()) {
                    Ok(panel) => self.review = Some(panel),
                    Err(err) => self.error = err.to_string(),
                }
            }
            if self.terminal {
                self.monitor.append(&e);
            }
            self.events.push(e);
        }
        if finished {
            self.work = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
    pub fn ui(&mut self, ctx: &egui::Context, balances: &mut crate::balances::Balances) -> bool {
        self.engine.usage = balances.book.clone();
        balances.dialog(ctx, &self.engine, &self.db);
        self.tick(ctx);
        let busy = self.busy();
        let mut leave = false;
        let mut select = None;
        egui::SidePanel::left("navigation")
            .default_width(246.)
            .width_range(230.0..=380.0)
            .show(ctx, |ui| {
                ui.add_space(12.);
                ui.heading("Neural");
                ui.add_space(18.);
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new("+   Nova conversa")
                            .min_size(egui::vec2(ui.available_width(), 34.)),
                    )
                    .clicked()
                {
                    self.show_brain = false;
                    select = Some(String::new());
                }
                ui.add_space(12.);
                if ui
                    .add_enabled(!busy, egui::Button::new("Escolher projeto…").frame(false))
                    .clicked()
                {
                    leave = true;
                }
                ui.separator();
                ui.label(
                    RichText::new(
                        self.folder
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    )
                    .strong(),
                )
                .on_hover_text(self.folder.display().to_string());
                ui.add_space(8.);
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 240.).max(80.))
                    .show_rows(ui, 26., self.history.len(), |ui, rows| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        for row in rows {
                            let e = &self.history[row];
                            let task = text(e, "task");
                            let id = text(e, "run");
                            ui.push_id(id, |ui| {
                                if ui
                                    .add_enabled(
                                        !busy,
                                        egui::SelectableLabel::new(
                                            self.selected == id,
                                            task.lines()
                                                .next()
                                                .unwrap_or("")
                                                .chars()
                                                .take(34)
                                                .collect::<String>(),
                                        ),
                                    )
                                    .on_hover_text(task)
                                    .clicked()
                                {
                                    select = Some(id.to_owned());
                                }
                            });
                        }
                    });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(21., 18.), egui::Sense::hover());
                        ui.painter().add(egui::Shape::line(
                            [
                                (0., 9.),
                                (5., 9.),
                                (8., 1.),
                                (12., 17.),
                                (15., 9.),
                                (20., 9.),
                            ]
                            .map(|(x, y)| rect.min + egui::vec2(x, y))
                            .to_vec(),
                            egui::Stroke::new(1.7_f32, GREEN),
                        ));
                        ui.label("Core local");
                    });
                    balances.sidebar(ui, &self.engine);
                    if ui
                        .toggle_value(&mut self.terminal, "Terminal e MCP")
                        .clicked()
                        && self.terminal
                    {
                        self.open_terminal();
                    }
                    if ui.toggle_value(&mut self.show_brain, "Brain").clicked()
                        && self.show_brain
                        && self.events.is_empty()
                        && self.prompt.is_empty()
                        && !busy
                        && let Err(e) = self.open_recent()
                    {
                        self.error = e.to_string();
                    }
                });
            });
        if let Some(run) = select
            && let Err(e) = self.select(run)
        {
            self.error = e.to_string();
        }
        if self.show_brain {
            self.terminal = false;
        }
        if self.terminal {
            if let Some(review) = &mut self.review {
                review.poll(ctx, &mut self.events);
            }
            if self
                .monitor
                .show(ctx, &self.engine.home, &self.folder, &self.db)
            {
                self.terminal = false;
            }
            return leave;
        }
        if self.show_brain {
            if let Some(review) = &mut self.review {
                review.poll(ctx, &mut self.events);
            }
            if let Some(action) = self.brain.show(ctx, &self.engine.config, &self.events) {
                self.show_brain = false;
                if let crate::brain_view::Action::Review(id) = action
                    && !busy
                    && let Some(event) = self
                        .events
                        .iter()
                        .rev()
                        .find(|e| e["type"] == "changes" && e["run"] == id)
                {
                    match ReviewPanel::open(event, self.folder.clone(), self.engine.home.clone()) {
                        Ok(view) => self.review = Some(view),
                        Err(e) => self.error = e.to_string(),
                    }
                }
            }
            return leave;
        }
        if let Some(review) = &mut self.review
            && review.show(ctx, &mut self.events, self.work.is_some())
        {
            self.review = None;
        }
        egui::TopBottomPanel::bottom("composer").show(ctx, |ui| {
            ui.add_space(8.);
            if !self.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &self.error);
            }
            let response = ui.add(
                egui::TextEdit::multiline(&mut self.prompt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Descreva a tarefa…"),
            );
            let shortcut = response.has_focus()
                && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
            let mut send = false;
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt("level")
                        .selected_text(
                            self.level
                                .map(|n| agent(&self.engine.config, n))
                                .unwrap_or("Automático"),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.level, None, "Automático");
                            for n in 1..=9 {
                                ui.selectable_value(
                                    &mut self.level,
                                    Some(n),
                                    format!("{n}   {}", agent(&self.engine.config, n)),
                                );
                            }
                        });
                    ui.selectable_value(&mut self.permission, "plan".into(), "Planejar");
                    ui.selectable_value(&mut self.permission, "edits".into(), "Permitir edições")
                        .on_hover_text("Os agentes poderão alterar arquivos do projeto.");
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.work.is_some() {
                        if ui.button("Parar").clicked() {
                            self.cancel();
                        }
                        ui.spinner();
                    } else {
                        let title = if self
                            .continuation()
                            .is_some_and(|(lv, _, _)| self.level.is_none_or(|n| n == lv))
                        {
                            "Continuar sessão"
                        } else {
                            "Enviar"
                        };
                        send = ui
                            .add_enabled(
                                !busy && !self.prompt.trim().is_empty(),
                                egui::Button::new(RichText::new(title).color(BG)).fill(ACCENT),
                            )
                            .on_hover_text("Ctrl+Enter")
                            .clicked();
                    }
                });
            });
            ui.add_space(6.);
            if send || shortcut {
                self.send(ctx);
            }
        });
        let mut inspect = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG).inner_margin(22))
            .show(ctx, |ui| {
                if self.events.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.3);
                        ui.heading("Nova conversa");
                        ui.colored_label(
                            MUTED,
                            "Escolha um agente ou deixe o Neural distribuir a tarefa.",
                        );
                    });
                }
                egui::ScrollArea::vertical()
                    .id_salt("thread")
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for event in &self.events {
                            match text(event, "type") {
                                "changes" => {
                                    let n = event["files"].as_array().map_or(0, Vec::len);
                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(format!("Revisar alterações ({n})")),
                                        )
                                        .clicked()
                                    {
                                        inspect = Some(event.clone());
                                    }
                                }
                                "snapshot_error" => {
                                    ui.colored_label(
                                        Color32::LIGHT_RED,
                                        format!("Revisão indisponível. {}", text(event, "error")),
                                    );
                                }
                                "task" => {
                                    ui.add_space(18.);
                                    ui.colored_label(ACCENT, "Você");
                                    ui.label(RichText::new(text(event, "task")).size(16.));
                                    ui.add_space(12.);
                                }
                                "classified" => {
                                    ui.colored_label(
                                        MUTED,
                                        format!("Orquestrador   /   Nível {}", event["level"]),
                                    );
                                }
                                "dispatch" => {
                                    ui.add_space(10.);
                                    ui.label(RichText::new(text(event, "agent")).strong());
                                }
                                "action" => {
                                    ui.colored_label(
                                        MUTED,
                                        format!(
                                            "{}   {}",
                                            text(event, "tool"),
                                            text(event, "target")
                                        ),
                                    );
                                }
                                "result" => {
                                    if event["status"] != "ok" {
                                        ui.colored_label(MUTED, text(event, "status"));
                                    }
                                }
                                "run_end" => {
                                    ui.label(RichText::new(text(event, "answer")).size(15.));
                                    ui.add_space(6.);
                                    ui.colored_label(
                                        MUTED,
                                        format!(
                                            "{}    {} tokens",
                                            text(event, "status"),
                                            event["tokens"]
                                        ),
                                    );
                                }
                                _ => {}
                            }
                        }
                    });
            });
        if let Some(event) = inspect {
            match ReviewPanel::open(&event, self.folder.clone(), self.engine.home.clone()) {
                Ok(review) => self.review = Some(review),
                Err(err) => self.error = err.to_string(),
            }
        }
        leave
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "uses the V2 CLI test double"]
    fn conversation_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("workspace");
        std::fs::create_dir(&project).unwrap();
        let profile = temp.path().join("rust-preview");
        let mut ws = Workspace::open(project.clone(), profile.clone()).unwrap();
        let ctx = egui::Context::default();
        let mut cfg = cli::defaults();
        cfg["warriors"]["gemini"] = json!({"cmd":["python",std::path::absolute("../tests/fake_cli.py").unwrap(),"fixture","reply:feito","reply:none"]});
        ws.engine = Engine::new(profile.clone(), cfg);
        ws.permission = "edits".into();
        ws.level = Some(1);
        ws.prompt = "Responda feito".into();
        ws.send(&ctx);
        let start = std::time::Instant::now();
        while ws.busy() {
            assert!(start.elapsed() < Duration::from_secs(10));
            ws.tick(&ctx);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(ws.events.last().unwrap()["answer"], "feito");
        let saved = ws.events.clone();
        let id = ws.selected.clone();
        drop(ws);
        let mut restored = Workspace::open(project, profile.clone()).unwrap();
        restored.select(id).unwrap();
        assert_eq!(restored.events, saved);
        assert!(
            Workspace::open(temp.path().into(), profile)
                .unwrap()
                .history
                .is_empty()
        );
    }
}
