use crate::{
    i18n::t,
    review_panel::ReviewPanel,
    settings_panel::{PERMISSIONS, Settings, Tab, thousands},
    theme::{self, Prefs, accent, bg, green, hint, muted, red, warn},
};
use eframe::egui::{self, RichText};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use neural::{
    attach,
    engine::{Mode, Request, Result},
    plan,
    runner::Runner,
    stats,
    store::Store,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
enum Route {
    Default,
    Model(String),
    Plan,
    Multi,
}
struct Draft {
    prompt: String,
    id: String,
    files: Vec<PathBuf>,
    changed: Instant,
    /// Tokens, or None when there is not enough history.
    estimate: Option<Option<u64>>,
}
impl Default for Draft {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            id: uuid::Uuid::new_v4().to_string(),
            files: vec![],
            changed: Instant::now(),
            estimate: None,
        }
    }
}
#[derive(Default)]
struct Palette {
    open: bool,
    query: String,
}
#[derive(Clone)]
enum Command {
    New,
    Project,
    Open(String),
    Brain,
    Terminal,
    Balances,
    Settings(Tab),
}

pub struct Workspace {
    runner: Runner,
    rx: mpsc::Receiver<Value>,
    db: Store,
    folder: PathBuf,
    branch: String,
    history: Vec<Value>,
    statuses: HashMap<String, String>,
    filter: String,
    selected: String,
    family: HashSet<String>,
    events: Vec<Value>,
    resumable: bool,
    draft: Draft,
    level: Option<u8>,
    route: Route,
    permission: String,
    error: String,
    brain: crate::brain_view::Brain,
    show_brain: bool,
    terminal: bool,
    monitor: crate::terminal::Terminal,
    review: Option<ReviewPanel>,
    palette: Palette,
    markdown: CommonMarkCache,
}
fn text<'a>(e: &'a Value, k: &str) -> &'a str {
    e[k].as_str().unwrap_or("")
}
fn agent(cfg: &Value, n: u8) -> &str {
    let i = usize::from(n - 1);
    text(&cfg["tiers"][i / 3]["agents"][i % 3], "name")
}
fn title(task: &str) -> String {
    task.lines().next().unwrap_or("").chars().take(60).collect()
}
fn state(status: &str) -> (&'static str, egui::Color32) {
    match status {
        "run" => (t("Em execução"), accent()),
        "ok" => (t("Concluído"), green()),
        "blocked" => (t("Precisa de você"), warn()),
        "partial" => (t("Parcial"), warn()),
        "quota" => (t("Sem saldo"), warn()),
        "cancelled" => (t("Cancelado"), muted()),
        "interrupted" => (t("Interrompido"), warn()),
        "unverified" => (t("Falhou na verificação"), red()),
        "escalate" => (t("Escalado"), warn()),
        "auth" => (t("Login necessário"), red()),
        "missing" => (t("CLI ausente"), red()),
        "timeout" => (t("Sem resposta"), red()),
        _ => (t("Falha"), red()),
    }
}
/// Read .git directly, so opening a project does not start a process.
fn branch(folder: &std::path::Path) -> String {
    let git = folder.join(".git");
    let dir = match std::fs::read_to_string(&git) {
        Ok(link) => folder.join(link.trim().strip_prefix("gitdir: ").unwrap_or("")),
        Err(_) => git,
    };
    let head = std::fs::read_to_string(dir.join("HEAD")).unwrap_or_default();
    match head.trim().strip_prefix("ref: refs/heads/") {
        Some(name) => name.into(),
        None => head.chars().take(7).collect(),
    }
}
impl Workspace {
    pub fn open(folder: PathBuf, runner: Runner) -> Result<Self> {
        if !folder.is_dir() {
            return Err(t("Pasta indisponível").into());
        }
        let folder = dunce::canonicalize(folder)?;
        let rx = runner.listen();
        let engine = runner.engine();
        let db = Store::open(&engine.home)?;
        Ok(Self {
            history: db.history(&folder)?,
            statuses: db.statuses()?,
            branch: branch(&folder),
            permission: text(&engine.config, "permission").into(),
            runner,
            rx,
            db,
            folder,
            filter: String::new(),
            selected: String::new(),
            family: HashSet::new(),
            events: vec![],
            resumable: false,
            draft: Draft::default(),
            level: None,
            route: Route::Default,
            error: String::new(),
            brain: Default::default(),
            show_brain: false,
            terminal: false,
            monitor: Default::default(),
            review: None,
            palette: Palette::default(),
            markdown: CommonMarkCache::default(),
        })
    }
    pub fn open_terminal(&mut self) {
        self.terminal = true;
        self.show_brain = false;
        self.monitor
            .load(&self.runner.engine().home, &self.folder, &self.db);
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
    fn check(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.error = e.to_string();
        }
    }
    fn reload(&mut self) -> Result<()> {
        self.history = self.db.history(&self.folder)?;
        self.statuses = self.db.statuses()?;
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
            events.extend(self.db.family(id, &self.folder)?);
        }
        self.brain.invalidate();
        self.family = events.iter().map(|e| text(e, "run").to_owned()).collect();
        self.family.insert(run.clone());
        self.resumable = !run.is_empty() && plan::resumable(&self.db, &run)?;
        self.selected = run;
        self.events = events;
        self.review = None;
        if let Some(event) = self.events.iter().rev().find(|e| e["type"] == "changes") {
            self.review = Some(self.panel(event)?);
        }
        self.error.clear();
        self.level = None;
        Ok(())
    }
    fn panel(&self, event: &Value) -> Result<ReviewPanel> {
        ReviewPanel::open(event, self.folder.clone(), self.runner.engine().home)
    }
    fn continuation(&self) -> Option<(u8, String, String)> {
        if self.route != Route::Default || self.running() {
            return None;
        }
        let e = self
            .events
            .iter()
            .rev()
            .take_while(|e| !matches!(text(e, "type"), "task" | "plan_start"))
            .find(|e| {
                e["type"] == "result"
                    && matches!(text(e, "status"), "ok" | "blocked")
                    && e["session"].is_string()
            })
            // A part of a plan has a session too, but it is not the conversation.
            .filter(|e| text(e, "run") == self.selected)?;
        let level: u8 = e["level"].as_u64()?.try_into().ok()?;
        self.level
            .is_none_or(|n| n == level)
            .then(|| (level, text(e, "warrior").into(), text(e, "session").into()))
    }
    fn running(&self) -> bool {
        !self.selected.is_empty()
            && (self.runner.active().iter().any(|a| a.0 == self.selected)
                || self
                    .runner
                    .waiting(&self.folder)
                    .iter()
                    .any(|w| w.0 == self.selected))
    }
    fn folder_busy(&self) -> bool {
        self.runner.active().iter().any(|a| a.1 == self.folder)
    }
    fn submit(&mut self, request: Request) -> Result<()> {
        let follows = request.resume.is_some();
        let id = self.runner.submit(request)?;
        if !follows {
            self.events.clear();
            self.family.clear();
        }
        self.review = None;
        self.resumable = false;
        self.family.insert(id.clone());
        self.selected = id;
        self.error.clear();
        Ok(())
    }
    fn send(&mut self) {
        if self.draft.prompt.trim().is_empty() || self.running() {
            return;
        }
        let resume = self.continuation();
        let draft = std::mem::take(&mut self.draft);
        let request = Request {
            task: draft.prompt.clone(),
            folder: self.folder.clone(),
            level: self.level.or(resume.as_ref().map(|r| r.0)),
            permission: self.permission.clone(),
            resume: resume.map(|(_, provider, id)| (self.selected.clone(), provider, id)),
            mode: match self.route {
                Route::Plan => Mode::Plan,
                Route::Multi => Mode::Multi,
                _ => Mode::Single,
            },
            strategy: match &self.route {
                Route::Model(name) => Some(name.clone()),
                _ => None,
            },
            draft: (!draft.files.is_empty()).then(|| draft.id.clone()),
            files: draft.files.clone(),
        };
        if let Err(e) = self.submit(request) {
            self.error = e.to_string();
            self.draft = draft;
        }
    }
    fn resume(&mut self) {
        let request = Request {
            folder: self.folder.clone(),
            permission: self.permission.clone(),
            mode: Mode::Resume(self.selected.clone()),
            ..Default::default()
        };
        let old = self.selected.clone();
        let result = self.submit(request);
        if result.is_err() {
            self.selected = old;
        }
        self.check(result);
    }
    fn attach(&mut self, save: impl Fn(&std::path::Path) -> Result<PathBuf>) {
        let home = self.runner.engine().home;
        let result = attach::folder(&home, &self.folder, &self.draft.id).and_then(|dir| save(&dir));
        match result {
            Ok(file) if !self.draft.files.contains(&file) => self.draft.files.push(file),
            Ok(_) => {}
            Err(e) => self.error = e.to_string(),
        }
    }
    fn paste_image(&mut self) {
        let image = arboard::Clipboard::new().and_then(|mut c| c.get_image());
        let Ok(image) = image else {
            self.error = t("Não há imagem na área de transferência.").into();
            return;
        };
        self.attach(|dir| {
            let mut png = std::io::Cursor::new(vec![]);
            image::write_buffer_with_format(
                &mut png,
                &image.bytes,
                image.width as u32,
                image.height as u32,
                image::ColorType::Rgba8,
                image::ImageFormat::Png,
            )?;
            attach::save(dir, "imagem.png", png.get_ref())
        });
    }
    fn tick(&mut self, ctx: &egui::Context) {
        for e in self.rx.try_iter().collect::<Vec<_>>() {
            let (kind, run) = (text(&e, "type"), text(&e, "run"));
            let mine = self.family.contains(run);
            match kind {
                "ui_error" => {
                    if mine {
                        self.error = text(&e, "error").into();
                    }
                    continue;
                }
                "idle" => continue,
                "run_end" | "plan_end" => {
                    self.statuses.insert(run.into(), text(&e, "status").into());
                    if run == self.selected {
                        self.resumable = plan::resumable(&self.db, run).unwrap_or(false);
                        if ctx.input(|i| i.viewport().focused == Some(false)) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                                egui::UserAttentionType::Informational,
                            ));
                        }
                    }
                }
                "task" | "plan_start"
                    if e["parent"].is_null()
                        && std::path::Path::new(text(&e, "cwd")) == self.folder
                        && !self.history.iter().any(|h| h["run"] == run) =>
                {
                    self.history.insert(0, e.clone());
                }
                _ => {}
            }
            if self.terminal && std::path::Path::new(text(&e, "cwd")) == self.folder || mine {
                self.monitor.append(&e);
            }
            if !(mine || self.family.contains(text(&e, "parent"))) {
                continue;
            }
            self.family.insert(run.into());
            // A conversation opened during the run already read this event from the database.
            let at = e["ts"].as_f64().unwrap_or(0.);
            let known = self
                .events
                .iter()
                .rev()
                .take_while(|x| x["ts"].as_f64().unwrap_or(0.) >= at)
                .any(|x| *x == e);
            if known {
                continue;
            }
            if kind == "changes" {
                match self.panel(&e) {
                    Ok(panel) => self.review = Some(panel),
                    Err(err) => self.error = err.to_string(),
                }
            }
            self.events.push(e);
        }
    }
    fn commands(&self) -> Vec<(String, Command)> {
        let mut list = vec![
            (t("Nova conversa").to_owned(), Command::New),
            (t("Escolher projeto…").into(), Command::Project),
            ("Brain".into(), Command::Brain),
            (t("Terminal e MCP").into(), Command::Terminal),
            (t("Saldos dos planos").into(), Command::Balances),
            (t("Configurações").into(), Command::Settings(Tab::General)),
            (t("Modelos").into(), Command::Settings(Tab::Models)),
            ("Skills".into(), Command::Settings(Tab::Skills)),
            (t("Estatísticas").into(), Command::Settings(Tab::Stats)),
            (t("Ajuda").into(), Command::Settings(Tab::Help)),
        ];
        list.extend(
            self.history
                .iter()
                .map(|e| (title(text(e, "task")), Command::Open(text(e, "run").into()))),
        );
        list
    }
    fn draw_palette(&mut self, ctx: &egui::Context) -> Option<Command> {
        if !self.palette.open {
            return None;
        }
        let query = self.palette.query.to_lowercase();
        let found: Vec<_> = self
            .commands()
            .into_iter()
            .filter(|c| c.0.to_lowercase().contains(&query))
            .take(12)
            .collect();
        let mut chosen = None;
        egui::Window::new(t("Comandos e conversas"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, [0., 90.])
            .show(ctx, |ui| {
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.palette.query)
                        .hint_text(hint(t("Buscar…")))
                        .desired_width(460.),
                );
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter {
                    chosen = found.first().map(|c| c.1.clone());
                } else {
                    input.request_focus();
                }
                for (i, (name, command)) in found.iter().enumerate() {
                    if ui.selectable_label(i == 0, name).clicked() {
                        chosen = Some(command.clone());
                    }
                }
            });
        if chosen.is_some() {
            self.palette = Palette::default();
        }
        chosen
    }
    fn menu(&mut self, ctx: &egui::Context) -> Option<Command> {
        let mut command = None;
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                let mut item = |ui: &mut egui::Ui, name: &'static str, key: &str, c: Command| {
                    if ui
                        .add(egui::Button::new(t(name)).shortcut_text(key))
                        .clicked()
                    {
                        command = Some(c);
                        ui.close_menu();
                    }
                };
                ui.menu_button(t("Arquivo"), |ui| {
                    item(ui, "Nova conversa", "Ctrl+N", Command::New);
                    item(ui, "Escolher projeto…", "Ctrl+O", Command::Project);
                    if ui.button(t("Abrir pasta no Windows")).clicked() {
                        ui.close_menu();
                        if let Err(e) = std::process::Command::new("explorer")
                            .arg(&self.folder)
                            .spawn()
                        {
                            self.error = e.to_string();
                        }
                    }
                    item(
                        ui,
                        "Configurações",
                        "Ctrl+,",
                        Command::Settings(Tab::General),
                    );
                    if ui.button(t("Sair")).clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button(t("Editar"), |ui| {
                    for (name, action) in [
                        ("Recortar", egui::ViewportCommand::RequestCut),
                        ("Copiar", egui::ViewportCommand::RequestCopy),
                        ("Colar", egui::ViewportCommand::RequestPaste),
                    ] {
                        if ui.button(t(name)).clicked() {
                            ui.ctx().send_viewport_cmd(action);
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button(t("Exibir"), |ui| {
                    item(ui, "Brain", "Ctrl+B", Command::Brain);
                    item(ui, "Terminal e MCP", "", Command::Terminal);
                    item(ui, "Saldos dos planos", "", Command::Balances);
                    item(ui, "Estatísticas", "", Command::Settings(Tab::Stats));
                });
                ui.menu_button(t("Ajuda"), |ui| {
                    item(ui, "Atalhos", "", Command::Settings(Tab::Help));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(muted(), &self.branch);
                    ui.label(
                        self.folder
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    )
                    .on_hover_text(self.folder.display().to_string());
                });
            });
        });
        ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            for (key, c) in [
                (Key::N, Command::New),
                (Key::O, Command::Project),
                (Key::B, Command::Brain),
                (Key::Comma, Command::Settings(Tab::General)),
            ] {
                if i.consume_key(Modifiers::COMMAND, key) {
                    command = Some(c);
                }
            }
            if i.consume_key(Modifiers::COMMAND, Key::K) {
                self.palette.open = !self.palette.open;
                self.palette.query.clear();
            }
            if self.palette.open && i.consume_key(Modifiers::NONE, Key::Escape) {
                self.palette.open = false;
            }
        });
        command
    }
    fn navigation(
        &mut self,
        ctx: &egui::Context,
        balances: &mut crate::balances::Balances,
    ) -> Option<Command> {
        let mut command = None;
        let mut stop = None;
        egui::SidePanel::left("navigation")
            .default_width(246.)
            .width_range(230.0..=380.0)
            .show(ctx, |ui| {
                ui.add_space(8.);
                if ui
                    .add(
                        egui::Button::new(t("+   Nova conversa"))
                            .min_size(egui::vec2(ui.available_width(), 34.)),
                    )
                    .clicked()
                {
                    command = Some(Command::New);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text(hint(t("Buscar conversas")))
                        .desired_width(f32::INFINITY),
                );
                let query = self.filter.to_lowercase();
                let rows: Vec<_> = self
                    .history
                    .iter()
                    .filter(|e| query.is_empty() || text(e, "task").to_lowercase().contains(&query))
                    .collect();
                let waiting = self.runner.waiting(&self.folder);
                for (id, task) in &waiting {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text(t("Tirar da fila"))
                            .clicked()
                        {
                            stop = Some(id.clone());
                        }
                        ui.colored_label(muted(), format!("{}   {}", t("Na fila"), title(task)))
                    });
                }
                let active = self.runner.active();
                let spacing = ui.spacing().clone();
                ui.spacing_mut().item_spacing.y = 2.;
                ui.spacing_mut().interact_size.y = 28.;
                ui.spacing_mut().button_padding = egui::vec2(8., 4.);
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 230.).max(80.))
                    .auto_shrink([false, false])
                    .show_rows(ui, 28., rows.len(), |ui, range| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        for e in &rows[range] {
                            let (task, id) = (text(e, "task"), text(e, "run"));
                            let status = if active.iter().any(|a| a.0 == id) {
                                "run"
                            } else {
                                self.statuses.get(id).map_or("interrupted", String::as_str)
                            };
                            let (name, color) = state(status);
                            ui.push_id(id, |ui| {
                                ui.horizontal(|ui| {
                                    let (dot, _) = ui.allocate_exact_size(
                                        egui::vec2(8., 18.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(dot.center(), 3.5, color);
                                    if ui
                                        .selectable_label(self.selected == id, title(task))
                                        .on_hover_text(format!(
                                            "{name}\n{}",
                                            task.chars().take(600).collect::<String>()
                                        ))
                                        .clicked()
                                    {
                                        command = Some(Command::Open(id.to_owned()));
                                    }
                                });
                            });
                        }
                    });
                *ui.spacing_mut() = spacing;
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.add_space(6.);
                    if ui.button(t("Configurações")).clicked() {
                        command = Some(Command::Settings(Tab::General));
                    }
                    balances.sidebar(ui, &self.runner.engine());
                    ui.spacing_mut().interact_size.y = 33.;
                    ui.horizontal(|ui| {
                        if ui.selectable_label(self.show_brain, "Brain").clicked() {
                            command = Some(Command::Brain);
                        }
                        if ui
                            .selectable_label(self.terminal, t("Terminal e MCP"))
                            .clicked()
                        {
                            command = Some(Command::Terminal);
                        }
                    });
                });
            });
        if let Some(id) = stop {
            let result = self.runner.cancel(&id);
            self.check(result);
        }
        command
    }
    /// Returns true when the user wants to choose another project.
    fn run_command(
        &mut self,
        command: Command,
        balances: &mut crate::balances::Balances,
        settings: &mut Settings,
    ) -> bool {
        match command {
            Command::Project => return true,
            Command::New | Command::Open(_) => {
                self.show_brain = false;
                self.terminal = false;
                let id = match command {
                    Command::Open(id) => id,
                    _ => String::new(),
                };
                let result = self.select(id);
                self.check(result);
            }
            Command::Brain => {
                self.show_brain = !self.show_brain;
                self.terminal = false;
                if self.show_brain && self.events.is_empty() && self.draft.prompt.is_empty() {
                    let result = self.open_recent();
                    self.check(result);
                }
            }
            Command::Terminal if self.terminal => self.terminal = false,
            Command::Terminal => self.open_terminal(),
            Command::Balances => balances.open = true,
            Command::Settings(tab) => settings.show_tab(tab, &self.runner),
        }
        false
    }
    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        balances: &mut crate::balances::Balances,
        settings: &mut Settings,
        prefs: &mut Prefs,
    ) -> bool {
        self.tick(ctx);
        let engine = self.runner.engine();
        balances.dialog(ctx, &engine, &self.db);
        settings.show(ctx, &self.runner, prefs);
        if std::mem::take(&mut settings.imported) {
            let result = self.reload();
            self.check(result);
        }
        let menu = self.menu(ctx);
        if (settings.open || balances.open || self.terminal)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if settings.open || balances.open {
                settings.open = false;
                balances.open = false;
            } else {
                self.terminal = false;
            }
        }
        let side = self.navigation(ctx, balances);
        let search = self.draw_palette(ctx);
        let mut leave = false;
        for command in [menu, side, search].into_iter().flatten() {
            leave |= self.run_command(command, balances, settings);
        }
        if self.terminal {
            if let Some(review) = &mut self.review {
                review.poll(ctx, &mut self.events);
            }
            if self.monitor.show(ctx, &engine.home, &self.folder, &self.db) {
                self.terminal = false;
            }
            return leave;
        }
        if self.show_brain {
            if let Some(review) = &mut self.review {
                review.poll(ctx, &mut self.events);
            }
            let action = theme::dark(ctx, || self.brain.show(ctx, &engine.config, &self.events));
            if let Some(action) = action {
                self.show_brain = false;
                if let crate::brain_view::Action::Review(id) = action
                    && let Some(event) = self
                        .events
                        .iter()
                        .rev()
                        .find(|e| e["type"] == "changes" && e["run"] == id)
                {
                    match self.panel(event) {
                        Ok(view) => self.review = Some(view),
                        Err(e) => self.error = e.to_string(),
                    }
                }
            }
            return leave;
        }
        let busy = self.folder_busy();
        if let Some(review) = &mut self.review
            && review.show(ctx, &mut self.events, busy)
        {
            self.review = None;
        }
        self.composer(ctx, &engine.config);
        self.thread(ctx);
        leave
    }
    fn estimate(&mut self, ctx: &egui::Context) {
        if self.draft.prompt.trim().is_empty() || self.draft.estimate.is_some() {
            return;
        }
        // Reading the history on every key press would make typing slow.
        let wait = Duration::from_millis(600).saturating_sub(self.draft.changed.elapsed());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        let model = match &self.route {
            Route::Model(name) => Some(name.as_str()),
            _ => None,
        };
        let value = stats::estimate(
            &self.db,
            &self.runner.engine(),
            &self.draft.prompt,
            model,
            self.level,
        );
        self.draft.estimate = Some(value.ok().and_then(|v| v["total"].as_u64()));
    }
    fn composer(&mut self, ctx: &egui::Context, cfg: &Value) {
        for file in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let Some(path) = file.path {
                self.attach(|dir| attach::import(dir, &path));
            }
        }
        self.estimate(ctx);
        let running = self.running();
        let follow = self.continuation().is_some();
        egui::TopBottomPanel::bottom("composer").show(ctx, |ui| {
            ui.add_space(8.);
            if !self.error.is_empty() {
                ui.colored_label(red(), &self.error);
            }
            if !self.draft.files.is_empty() {
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    for (i, file) in self.draft.files.iter().enumerate() {
                        let name = file.file_name().unwrap_or_default().to_string_lossy();
                        let name = name.split_once('-').map_or(&*name, |n| n.1);
                        if ui
                            .button(format!("{name}   ×"))
                            .on_hover_text(t("Remover anexo"))
                            .clicked()
                        {
                            remove = Some(i);
                        }
                    }
                });
                if let Some(i) = remove {
                    self.draft.files.remove(i);
                }
            }
            let response = ui.add(
                egui::TextEdit::multiline(&mut self.draft.prompt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text(hint(if self.route == Route::Multi {
                        t("Escreva uma tarefa por linha…")
                    } else {
                        t("Descreva a tarefa…")
                    })),
            );
            if response.changed() {
                self.draft.changed = Instant::now();
                self.draft.estimate = None;
            }
            let shortcut = response.has_focus()
                && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
            let mut send = false;
            let before = (self.level, self.route.clone());
            // Same height as a button, so the wrapped row stays aligned.
            ui.spacing_mut().interact_size.y = 33.;
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("+", |ui| {
                    if ui.button(t("Anexar arquivos…")).clicked() {
                        ui.close_menu();
                        for path in rfd::FileDialog::new().pick_files().unwrap_or_default() {
                            self.attach(|dir| attach::import(dir, &path));
                        }
                    }
                    if ui.button(t("Colar imagem")).clicked() {
                        ui.close_menu();
                        self.paste_image();
                    }
                })
                .response
                .on_hover_text(t("Anexar"));
                let route = match &self.route {
                    Route::Default => t("Modelo padrão"),
                    Route::Model(name) => name,
                    Route::Plan => t("Dividir em partes"),
                    Route::Multi => t("Uma tarefa por linha"),
                };
                egui::ComboBox::from_id_salt("route")
                    .selected_text(route)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.route, Route::Default, t("Modelo padrão"))
                            .on_hover_text(text(cfg, "strategy"));
                        for (name, model) in cfg["strategies"].as_object().into_iter().flatten() {
                            ui.selectable_value(&mut self.route, Route::Model(name.clone()), name)
                                .on_hover_text(text(model, "description"));
                        }
                        ui.separator();
                        ui.selectable_value(&mut self.route, Route::Plan, t("Dividir em partes"))
                            .on_hover_text(t(
                                "O orquestrador divide a tarefa e as partes rodam em paralelo.",
                            ));
                        ui.selectable_value(
                            &mut self.route,
                            Route::Multi,
                            t("Uma tarefa por linha"),
                        );
                    });
                let leveled = !matches!(self.route, Route::Plan | Route::Multi);
                if !leveled {
                    self.level = None;
                }
                ui.add_enabled_ui(leveled, |ui| {
                    egui::ComboBox::from_id_salt("level")
                        .selected_text(self.level.map_or(t("Automático"), |n| agent(cfg, n)))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.level, None, t("Automático"));
                            for n in 1..=9 {
                                ui.selectable_value(
                                    &mut self.level,
                                    Some(n),
                                    format!("{n}   {}", agent(cfg, n)),
                                );
                            }
                        });
                });
                let current = PERMISSIONS.iter().find(|p| p.0 == self.permission);
                egui::ComboBox::from_id_salt("permission")
                    .selected_text(current.map_or("", |p| t(p.1)))
                    .show_ui(ui, |ui| {
                        for (key, name, help) in PERMISSIONS {
                            ui.selectable_value(&mut self.permission, key.into(), t(name))
                                .on_hover_text(t(help));
                        }
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if running {
                        if ui.button(t("Parar")).clicked() {
                            let result = self.runner.cancel(&self.selected);
                            self.check(result);
                        }
                        ui.spinner();
                    } else {
                        let name = if follow {
                            t("Continuar sessão")
                        } else {
                            t("Enviar")
                        };
                        send = ui
                            .add_enabled(
                                !self.draft.prompt.trim().is_empty(),
                                egui::Button::new(RichText::new(name).color(bg())).fill(accent()),
                            )
                            .on_hover_text("Ctrl+Enter")
                            .clicked();
                    }
                    if let Some(tokens) = self.draft.estimate
                        && leveled
                    {
                        ui.colored_label(
                            muted(),
                            tokens.map_or("—".into(), |n| format!("~{} tokens", thousands(n))),
                        )
                        .on_hover_text(t("Estimativa se a primeira tentativa resolver."));
                    }
                });
            });
            if before != (self.level, self.route.clone()) {
                self.draft.estimate = None;
            }
            ui.add_space(6.);
            if send || shortcut {
                self.send();
            }
        });
    }
    fn thread(&mut self, ctx: &egui::Context) {
        let mut inspect = None;
        let mut resume = false;
        let running = self.running();
        let queued = self
            .runner
            .waiting(&self.folder)
            .iter()
            .any(|w| w.0 == self.selected);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(bg()).inner_margin(22))
            .show(ctx, |ui| {
                if self.events.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.3);
                        ui.heading(if queued { t("Na fila") } else { t("Nova conversa") });
                        ui.colored_label(
                            muted(),
                            if queued {
                                t("Esta tarefa começa quando a anterior deste projeto terminar.")
                            } else {
                                t("Escolha um agente ou deixe o Neural distribuir a tarefa.")
                            },
                        );
                    });
                }
                egui::ScrollArea::vertical()
                    .id_salt("thread")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let mut runs: Vec<(&str, Vec<&Value>)> = vec![];
                        for e in &self.events {
                            let id = text(e, "run");
                            match runs.iter_mut().find(|r| r.0 == id) {
                                Some(run) => run.1.push(e),
                                None => runs.push((id, vec![e])),
                            }
                        }
                        let parent = |events: &[&Value]| {
                            events
                                .iter()
                                .find(|e| e["type"] == "task")
                                .map_or("", |e| text(e, "parent"))
                                .to_owned()
                        };
                        let markdown = &mut self.markdown;
                        for (id, events) in runs.iter().filter(|r| parent(&r.1).is_empty()) {
                            // The final answer of a plan comes after its parts.
                            let (end, body): (Vec<&Value>, Vec<&Value>) =
                                events.iter().partition(|e| e["type"] == "plan_end");
                            draw(ui, &body, markdown, &mut inspect);
                            for (child, events) in runs.iter().filter(|r| parent(&r.1) == *id) {
                                let find = |kind: &str| events.iter().rfind(|e| e["type"] == kind);
                                let status = find("run_end").map_or("run", |e| text(e, "status"));
                                let (name, color) = state(status);
                                let agent = find("dispatch").map_or("", |e| text(e, "agent"));
                                let task = find("task").map_or("", |e| text(e, "task"));
                                let part = find("task").and_then(|e| e["part"].as_u64());
                                let head = format!(
                                    "{}{agent} · {name} · {}",
                                    part.map_or(String::new(), |n| format!("{} · ", n + 1)),
                                    title(task)
                                );
                                egui::CollapsingHeader::new(RichText::new(head).color(color))
                                    .id_salt(child)
                                    .show(ui, |ui| draw(ui, events, markdown, &mut inspect));
                            }
                            draw(ui, &end, markdown, &mut inspect);
                        }
                        if self.resumable && !running {
                            ui.add_space(8.);
                            resume = ui
                                .button(t("Retomar"))
                                .on_hover_text(t("Continua do ponto em que parou, sem repetir as partes prontas."))
                                .clicked();
                        }
                    });
            });
        if resume {
            self.resume();
        }
        if let Some(event) = inspect {
            match self.panel(&event) {
                Ok(review) => self.review = Some(review),
                Err(err) => self.error = err.to_string(),
            }
        }
    }
}
fn draw(
    ui: &mut egui::Ui,
    events: &[&Value],
    markdown: &mut CommonMarkCache,
    inspect: &mut Option<Value>,
) {
    let actions: Vec<_> = events.iter().filter(|e| e["type"] == "action").collect();
    // Only the latest actions stay open. A long run can report thousands of them.
    let first = actions.len().saturating_sub(6);
    let mut seen = 0;
    let note = |ui: &mut egui::Ui, line: String| {
        ui.colored_label(muted(), line);
    };
    for event in events {
        match text(event, "type") {
            "changes" => {
                let n = event["files"].as_array().map_or(0, Vec::len);
                if ui
                    .button(format!("{} ({n})", t("Revisar alterações")))
                    .clicked()
                {
                    *inspect = Some((*event).clone());
                }
            }
            "snapshot_error" => {
                ui.colored_label(
                    red(),
                    format!("{} {}", t("Revisão indisponível."), text(event, "error")),
                );
            }
            "task" | "plan_start" => {
                let task = text(event, "task");
                let (task, files) = task.split_once(attach::MARK).unwrap_or((task, ""));
                ui.add_space(18.);
                if event["parent"].is_null() {
                    ui.colored_label(accent(), t("Você"));
                }
                ui.add(egui::Label::new(RichText::new(task).size(16.)).wrap());
                let count = files.lines().filter(|l| l.starts_with("- ")).count();
                if count > 0 {
                    note(ui, format!("{}: {count}", t("Anexos")));
                }
                ui.add_space(12.);
            }
            "planned" => {
                for (i, part) in event["subtasks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    note(
                        ui,
                        format!("{}. {}", i + 1, title(part.as_str().unwrap_or(""))),
                    );
                }
            }
            "waiting" => note(
                ui,
                match text(event, "reason") {
                    "folder" => t("Aguardando a pasta ficar livre"),
                    "merge" => t("Aguardando a integração de outra parte"),
                    _ => t("Aguardando uma vaga"),
                }
                .into(),
            ),
            "classified" => note(
                ui,
                format!(
                    "{}   /   {} {}",
                    t("Orquestrador"),
                    t("Nível"),
                    event["level"]
                ),
            ),
            "skip" => note(
                ui,
                format!("{} {}", t("IA sem saldo no nível"), event["level"]),
            ),
            "dispatch" => {
                ui.add_space(10.);
                ui.strong(text(event, "agent"));
            }
            "action" => {
                seen += 1;
                if seen == 1 && first > 0 {
                    ui.push_id((text(event, "run"), "actions"), |ui| {
                        ui.collapsing(format!("{} ({first})", t("Ações anteriores")), |ui| {
                            for e in &actions[..first] {
                                note(ui, format!("{}   {}", text(e, "tool"), text(e, "target")));
                            }
                        });
                    });
                }
                if seen > first {
                    note(
                        ui,
                        format!("{}   {}", text(event, "tool"), text(event, "target")),
                    );
                }
            }
            "verify" => {
                let ok = event["ok"] == true;
                let name = if ok {
                    t("Verificação aprovada")
                } else {
                    t("Verificação reprovada")
                };
                let response = ui.colored_label(if ok { green() } else { red() }, name);
                response.on_hover_text(neural::protocol::tail(text(event, "log"), 1200));
                for key in ["regressions", "missing"] {
                    for test in event[key].as_array().into_iter().flatten() {
                        note(ui, test.as_str().unwrap_or("").into());
                    }
                }
            }
            "step_skipped" => note(
                ui,
                format!(
                    "{}: {}",
                    t("Etapa dispensada pela verificação"),
                    text(event, "name")
                ),
            ),
            "merge" => {
                let conflicts = event["conflicts"].as_array().map_or(0, Vec::len);
                let files = event["files"].as_array().map_or(0, Vec::len);
                note(
                    ui,
                    format!(
                        "{} {}: {files} {}",
                        t("Integração da parte"),
                        event["part"],
                        t("arquivos")
                    ),
                );
                if conflicts > 0 {
                    ui.colored_label(warn(), format!("{}: {conflicts}", t("Conflitos")));
                }
            }
            "result" if event["status"] != "ok" => {
                let (name, color) = state(text(event, "status"));
                ui.colored_label(color, name);
            }
            "run_end" | "plan_end" => {
                let (name, color) = state(text(event, "status"));
                let answer = text(event, "answer");
                ui.push_id((text(event, "run"), "answer"), |ui| {
                    CommonMarkViewer::new().show(ui, markdown, answer);
                });
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.colored_label(color, name);
                    if let Some(n) = event["tokens"].as_u64().filter(|n| *n > 0) {
                        note(ui, format!("{} tokens", thousands(n)));
                    }
                    if !answer.is_empty() && ui.small_button(t("Copiar")).clicked() {
                        ui.ctx().copy_text(answer.into());
                    }
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neural::{cli, engine::Engine};
    use serde_json::json;
    #[test]
    #[ignore = "uses the V2 CLI test double"]
    fn conversation_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("workspace");
        std::fs::create_dir(&project).unwrap();
        let profile = temp.path().join("rust-preview");
        let mut cfg = cli::defaults();
        cfg["warriors"]["gemini"] = json!({"cmd":["python",std::path::absolute("../tests/fake_cli.py").unwrap(),"fixture","reply:feito","reply:none"]});
        let runner = Runner::open(Engine::new(profile, cfg), || {}).unwrap();
        let mut ws = Workspace::open(project.clone(), runner.clone()).unwrap();
        let ctx = egui::Context::default();
        ws.permission = "edits".into();
        ws.level = Some(1);
        let (mut balances, mut settings, mut prefs) = Default::default();
        let mut frame = |ws: &mut Workspace, events: Vec<egui::Event>| {
            let modifiers = events.iter().find_map(|e| match e {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            });
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 820.),
                )),
                modifiers: modifiers.unwrap_or_default(),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                ws.ui(ctx, &mut balances, &mut settings, &mut prefs);
            });
        };
        let click = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(700., 725.),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut ws, vec![]);
        frame(
            &mut ws,
            vec![egui::Event::PointerMoved(egui::pos2(700., 725.))],
        );
        frame(&mut ws, vec![click(true)]);
        frame(&mut ws, vec![click(false)]);
        frame(&mut ws, vec![egui::Event::Text("Responda feito".into())]);
        assert_eq!(ws.draft.prompt, "Responda feito");
        let key = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        };
        frame(&mut ws, vec![key]);
        assert_eq!(ws.draft.prompt, "");
        let start = Instant::now();
        while ws.running() {
            assert!(start.elapsed() < Duration::from_secs(10));
            ws.tick(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        ws.tick(&ctx);
        assert_eq!(ws.events.last().unwrap()["answer"], "feito");
        assert_eq!(ws.history[0]["task"], "Responda feito");
        frame(&mut ws, vec![]);
        let (saved, id) = (ws.events.clone(), ws.selected.clone());
        assert_eq!(ws.statuses[&id], "ok");
        drop(ws);
        let mut restored = Workspace::open(project, runner.clone()).unwrap();
        restored.select(id).unwrap();
        assert_eq!(restored.events, saved);
        let other = temp.path().join("outro");
        std::fs::create_dir(&other).unwrap();
        assert!(Workspace::open(other, runner).unwrap().history.is_empty());
    }
}
