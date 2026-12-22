#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod balances;
mod brain_view;
mod i18n;
mod review_panel;
mod settings_panel;
mod terminal;
mod theme;
mod workspace;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, Vec2, pos2};
use i18n::t;
use neural::{
    cli::{self, Health, PROVIDERS},
    engine::Engine,
    runner::Runner,
    settings,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use theme::{accent, bg, green, muted};

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--statusline") {
        if neural::usage::claude::statusline().is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--check-balances") {
        for (key, label) in cli::PROVIDERS {
            match neural::usage::read(key, &AtomicBool::new(false)) {
                Ok(sample) => println!(
                    "{}: {} windows, {} with percentages",
                    label,
                    sample.windows.len(),
                    sample.windows.iter().filter(|w| w.left.is_some()).count()
                ),
                Err(error) => eprintln!("{label}: {error}"),
            }
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280., 820.])
            .with_min_inner_size([960., 600.])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../../build/icon.png"))
                    .unwrap_or_default(),
            ),
        ..Default::default()
    };
    eframe::run_native(
        "Neural",
        options,
        Box::new(|cc| Ok(Box::new(Desktop::new(&cc.egui_ctx)))),
    )
}

struct Desktop {
    health: [Health; 3],
    results: mpsc::Receiver<(usize, Health)>,
    cancel: Arc<AtomicBool>,
    folder: Option<PathBuf>,
    balances: balances::Balances,
    workspace: Option<workspace::Workspace>,
    runner: Option<Runner>,
    settings: settings_panel::Settings,
    prefs: theme::Prefs,
    projects: neural::projects::Projects,
    recent: bool,
    login: Option<std::process::Child>,
    error: String,
    smoke: bool,
    start: Instant,
    wave: egui::TextureHandle,
}

fn welcome_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let mut pixels = Vec::new();
    let nodes = [
        (-15., -3., [214., 212., 255.]),
        (-6., 1.5, [123., 147., 255.]),
        (3.5, -0.5, [55., 211., 181.]),
        (10., -3.5, [232., 130., 90.]),
    ];
    for j in 0..225 {
        for i in 0..375 {
            let (x, y) = ((i as f32 - 187.5) / 10.5, j as f32);
            let mut rgb = [16., 17., 22.];
            for (z, color) in [(-4.5, [36., 55., 103.]), (7.5, [22., 30., 68.])] {
                let d = (y - (117. + z * 4. - ground(x, z) * 10.5)) / 17.;
                for k in 0..3 {
                    rgb[k] += color[k] * (-d * d).exp() * 0.55;
                }
            }
            for (u, z, color) in nodes {
                let d = ((x - u) / 2.7).powi(2)
                    + ((y - 117. - z * 4. + ground(u, z) * 10.5) / 17.).powi(2);
                for k in 0..3 {
                    rgb[k] += color[k] * (-d).exp() * 0.14;
                }
            }
            pixels.push(Color32::from_rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8));
        }
    }
    ctx.load_texture(
        "Brain",
        egui::ColorImage {
            size: [375, 225],
            pixels,
        },
        egui::TextureOptions::LINEAR,
    )
}

fn ground(x: f32, z: f32) -> f32 {
    let back = (-(z + 4.5 - 2.4 * (x * 0.16 + 1.).sin()).powi(2) / 16.).exp()
        * (3. + 1.6 * (x * 0.29 + 2.).sin());
    let front = (-(z - 7.5 - 1.6 * (x * 0.21).sin()).powi(2) / 5.).exp()
        * (1.8 + 0.9 * (x * 0.4 + 1.).sin());
    back + front + 0.35 * (x * 0.7 + z * 0.5).sin() * (z * 0.6).cos() - 1.4
}

impl Desktop {
    fn new(ctx: &egui::Context) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        if let Some(root) = std::env::var_os("WINDIR") {
            let base = PathBuf::from(root).join("Fonts");
            for (file, family) in [
                ("seguisym.ttf", "symbols"),
                ("segoeui.ttf", "body"),
                ("seguisb.ttf", "semibold"),
            ] {
                if let Ok(bytes) = std::fs::read(base.join(file)) {
                    fonts
                        .font_data
                        .insert(family.into(), egui::FontData::from_owned(bytes).into());
                    let key = if family == "semibold" {
                        egui::FontFamily::Name(family.into())
                    } else {
                        egui::FontFamily::Proportional
                    };
                    fonts
                        .families
                        .entry(key)
                        .or_default()
                        .insert(0, family.into());
                }
            }
        }
        let bold = egui::FontFamily::Name("semibold".into());
        if !fonts.families.contains_key(&bold) {
            fonts.families.insert(
                bold,
                fonts.families[&egui::FontFamily::Proportional].clone(),
            );
        }
        ctx.set_fonts(fonts);
        theme::install(ctx);
        let mut app = Self {
            health: [Health::Checking; 3],
            results: mpsc::channel().1,
            cancel: Arc::default(),
            folder: None,
            balances: Default::default(),
            workspace: None,
            runner: None,
            settings: Default::default(),
            prefs: Default::default(),
            projects: Default::default(),
            recent: false,
            login: None,
            error: String::new(),
            smoke: std::env::args().any(|a| a == "--smoke"),
            start: Instant::now(),
            wave: welcome_texture(ctx),
        };
        if app.smoke
            && let Some(dir) = std::env::var_os("NEURAL_SMOKE_WORKSPACE")
        {
            let path = PathBuf::from(dir);
            std::fs::create_dir_all(path.join("project")).expect("smoke project");
            let runner = app.start(path.join("profile"), ctx).expect("smoke profile");
            let mut ws = workspace::Workspace::open(path.join("project"), runner.clone())
                .expect("smoke workspace");
            if let Ok(tab) = std::env::var("NEURAL_SMOKE_SETTINGS") {
                app.settings.show_tab(settings_panel::tab(&tab), &runner);
            }
            ws.open_recent().expect("smoke history");
            if let Ok(mode) = std::env::var("NEURAL_SMOKE_BRAIN") {
                ws.open_brain(mode == "all");
            }
            if std::env::var_os("NEURAL_SMOKE_TERMINAL").is_some() {
                ws.open_terminal();
            }
            app.workspace = Some(ws);
        }
        if !app.smoke
            && let Err(e) = app.restore(ctx)
        {
            app.error = e.to_string();
        }
        app.check(ctx);
        app
    }
    fn start(&mut self, home: PathBuf, ctx: &egui::Context) -> neural::engine::Result<Runner> {
        self.prefs = theme::Prefs::load(&home);
        self.prefs.apply(ctx);
        let config = settings::load(&home)?;
        let mut engine = Engine::new(home, config);
        engine.usage = self.balances.book.clone();
        let ctx = ctx.clone();
        let runner = Runner::open(engine, move || ctx.request_repaint())?;
        self.runner = Some(runner.clone());
        Ok(runner)
    }
    fn restore(&mut self, ctx: &egui::Context) -> neural::engine::Result<()> {
        self.start(settings::home(), ctx)?;
        self.projects = neural::projects::Projects::load(&settings::home())?;
        if let Some(dir) = self.projects.current().map(PathBuf::from) {
            self.open_project(dir, false)?;
        }
        Ok(())
    }
    fn open_project(&mut self, path: PathBuf, save: bool) -> neural::engine::Result<()> {
        let folder = self.projects.validate(&path)?;
        let runner = self
            .runner
            .clone()
            .ok_or(t("O perfil do Neural não está disponível."))?;
        let ws = workspace::Workspace::open(folder, runner)?;
        self.projects.activate(&path)?;
        if save {
            self.projects.save(&settings::home())?;
        }
        self.workspace = Some(ws);
        self.folder = Some(path);
        self.recent = false;
        self.error.clear();
        Ok(())
    }
    fn recents(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut choice = None;
        egui::Window::new(t("Projetos recentes"))
            .collapsible(false)
            .resizable(true)
            .default_width(520.)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(340.)
                    .show(ui, |ui| {
                        for path in self.projects.list() {
                            ui.horizontal(|ui| {
                                if ui
                                    .button(t("Remover"))
                                    .on_hover_text(t("Remover apenas da lista"))
                                    .clicked()
                                {
                                    choice = Some((true, path.to_owned()));
                                }
                                if ui.link(path.display().to_string()).clicked() {
                                    choice = Some((false, path.to_owned()));
                                }
                            });
                        }
                    });
            });
        self.recent = open;
        if let Some((remove, path)) = choice {
            if remove {
                self.projects.forget(&path);
                if let Err(e) = self.projects.save(&settings::home()) {
                    self.error = e.to_string();
                }
                if self.folder.as_ref() == Some(&path) {
                    self.folder = None;
                }
                self.recent = self.projects.list().next().is_some();
            } else if let Err(e) = self.open_project(path, true) {
                self.error = e.to_string();
                self.recent = false;
            }
        }
    }
    fn check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.results = rx;
        self.health.fill(Health::Checking);
        let config = self
            .runner
            .as_ref()
            .map_or_else(cli::defaults, |r| (*r.engine().config).clone());
        for (i, (key, _)) in PROVIDERS.iter().enumerate() {
            let spec = config["warriors"][key].clone();
            let (ctx, tx, cancel) = (ctx.clone(), tx.clone(), self.cancel.clone());
            std::thread::spawn(move || {
                let _ = tx.send((i, cli::doctor(&spec, &cancel)));
                ctx.request_repaint();
            });
        }
    }
    fn welcome(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        ui.painter().image(
            self.wave.id(),
            rect,
            egui::Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let x = rect.center().x - 255.;
        let y = rect.center().y - 225.;
        let p = ui.painter().clone();
        let label = |a: f32, b: f32, text: &str, size: f32, color, align| {
            p.text(
                pos2(x + a, y + b),
                align,
                text,
                if (size >= 16. && a != 20. && a != 191.) || a == 48. {
                    FontId::new(size, egui::FontFamily::Name("semibold".into()))
                } else {
                    FontId::proportional(size)
                },
                color,
            );
        };
        let center = Align2::CENTER_CENTER;
        let left = Align2::LEFT_CENTER;
        let white = Color32::WHITE;
        for (a, b) in [
            ((232., 47.), (232., 5.)),
            ((232., 5.), (278., 47.)),
            ((278., 47.), (278., 5.)),
        ] {
            p.line_segment(
                [pos2(x + a.0, y + a.1), pos2(x + b.0, y + b.1)],
                Stroke::new(10_f32, accent()),
            );
        }
        label(255., 86., t("Boas-vindas ao Neural"), 30., white, center);
        label(
            255.,
            119.,
            t("Conecte suas IAs e escolha a pasta do projeto."),
            15.,
            muted(),
            center,
        );
        label(0., 168., t("Conexões"), 16., white, left);
        let button = |ui: &mut egui::Ui, a, b, text: &str| {
            ui.put(
                egui::Rect::from_min_size(pos2(x + a, y + b - 15.), Vec2::new(120., 30.)),
                egui::Button::new(RichText::new(text).size(14.).color(accent())).frame(false),
            )
            .clicked()
        };
        if (!self.health.contains(&Health::Checking) && self.balances.ready())
            && button(ui, 390., 168., t("Verificar agora"))
        {
            self.check(ui.ctx());
        }
        for (i, (_, name)) in PROVIDERS.iter().enumerate() {
            let v = 209. + i as f32 * 42.;
            label(
                20.,
                v,
                ["✦", "✳", "</>"][i],
                18.,
                [accent(), Color32::from_rgb(232, 130, 90), white][i],
                center,
            );
            label(48., v, name, 14., white, left);
            let text = match self.health[i] {
                Health::Checking => t("Verificando"),
                Health::Ready => t("Conectado"),
                Health::Offline => t("Desconectado"),
                Health::Missing => t("Não instalado"),
                Health::Timeout => t("Sem resposta"),
            };
            let pos = pos2(x + 191., y + v);
            match self.health[i] {
                Health::Ready => {
                    p.add(egui::Shape::line(
                        vec![
                            pos + Vec2::new(-5., 0.),
                            pos + Vec2::new(-1., 4.),
                            pos + Vec2::new(6., -4.),
                        ],
                        Stroke::new(1.8_f32, green()),
                    ));
                }
                Health::Checking => {
                    ui.put(
                        egui::Rect::from_center_size(pos, Vec2::splat(17.)),
                        egui::Spinner::new().size(15.).color(accent()),
                    );
                }
                _ => {
                    p.circle_stroke(pos, 6., Stroke::new(1.5_f32, muted()));
                    p.line_segment(
                        [pos - Vec2::new(4., -4.), pos + Vec2::new(4., -4.)],
                        Stroke::new(1.5_f32, muted()),
                    );
                }
            }
            label(210., v, text, 14., white, left);
            if matches!(self.health[i], Health::Offline | Health::Timeout)
                && self.login.is_none()
                && button(ui, 390., v, t("Conectar"))
            {
                match cli::login(PROVIDERS[i].0) {
                    Ok(child) => {
                        self.login = Some(child);
                        self.health[i] = Health::Checking;
                    }
                    Err(e) => self.error = e.to_string(),
                }
            }
            if self.health[i] == Health::Missing && button(ui, 390., v, t("Como instalar")) {
                let cfg = cli::defaults();
                ui.ctx().copy_text(
                    cfg["warriors"][PROVIDERS[i].0]["install"]
                        .as_str()
                        .unwrap_or_default()
                        .split("   (")
                        .next()
                        .unwrap_or_default()
                        .into(),
                );
                self.error = t("Comando de instalação copiado. Revise antes de executar.").into();
            }
        }
        label(0., 344., t("Pasta do projeto"), 16., white, left);
        if self.projects.list().next().is_some() && button(ui, 390., 344., t("Recentes")) {
            self.recent = true;
        }
        let folder = self
            .folder
            .as_ref()
            .map(|f| f.display().to_string())
            .unwrap_or_else(|| t("Nenhuma pasta escolhida ainda.").to_owned());
        let f = pos2(x + 11., y + 376.);
        p.add(egui::Shape::line(
            [
                (0., 0.),
                (7., 0.),
                (9., 2.),
                (18., 2.),
                (18., 13.),
                (0., 13.),
                (0., 0.),
            ]
            .map(|(a, b)| f + Vec2::new(a, b))
            .to_vec(),
            Stroke::new(1.5_f32, muted()),
        ));
        p.with_clip_rect(egui::Rect::from_min_size(
            pos2(x, y + 363.),
            Vec2::new(378., 38.),
        ))
        .text(
            pos2(x + 48., y + 382.),
            left,
            folder,
            FontId::proportional(14.),
            muted(),
        );
        if button(ui, 390., 382., t("Escolher pasta"))
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            match self.projects.picked(&dir) {
                Ok(()) => {
                    self.folder = Some(dir);
                    self.error.clear();
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        if !self.error.is_empty() {
            label(0., 480., &self.error, 14., crate::theme::red(), left);
        }
        ui.add_enabled_ui(self.folder.is_some(), |ui| {
            if ui
                .put(
                    egui::Rect::from_min_size(pos2(x, y + 418.), Vec2::new(510., 42.)),
                    egui::Button::new(
                        RichText::new(format!("{}  →", t("Criar projeto")))
                            .size(15.)
                            .color(bg()),
                    )
                    .fill(accent()),
                )
                .clicked()
                && let Some(dir) = self.folder.clone()
                && let Err(e) = self.open_project(dir, true)
            {
                self.error = e.to_string();
            }
        });
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(runner) = &self.runner {
            runner.close();
        }
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(child) = self.login.as_mut() {
            ctx.request_repaint_after(Duration::from_millis(400));
            if !matches!(child.try_wait(), Ok(None)) {
                self.login = None;
                self.check(ctx);
            }
        }
        for (i, status) in self.results.try_iter() {
            self.health[i] = status;
        }
        let show_balances = self.smoke && std::env::var_os("NEURAL_SMOKE_BALANCES").is_some();
        if !self.smoke || show_balances {
            self.balances.tick(ctx);
        }
        theme::sync(ctx);
        if let Some(ws) = &mut self.workspace {
            self.balances.open |= show_balances;
            if ws.ui(ctx, &mut self.balances, &mut self.settings, &mut self.prefs) {
                self.workspace = None;
            }
        } else {
            theme::dark(ctx, || {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(bg()))
                    .show(ctx, |ui| self.welcome(ui));
            });
        }
        if self.recent {
            self.recents(ctx);
        }
        if self.smoke {
            ctx.request_repaint_after(Duration::from_millis(200));
            if (!self.health.contains(&Health::Checking) && self.balances.ready())
                || self.start.elapsed() > Duration::from_secs(65)
            {
                if let Some(file) = std::env::var_os("NEURAL_SMOKE_SCREENSHOT") {
                    let shot = ctx.input(|i| {
                        i.events.iter().find_map(|event| match event {
                            egui::Event::Screenshot { image, .. } => Some(image.clone()),
                            _ => None,
                        })
                    });
                    if let Some(image) = shot {
                        let rgba: Vec<u8> = image
                            .pixels
                            .iter()
                            .flat_map(|pixel| pixel.to_array())
                            .collect();
                        image::save_buffer(
                            &file,
                            &rgba,
                            image.width() as u32,
                            image.height() as u32,
                            image::ColorType::Rgba8,
                        )
                        .expect("screenshot");
                    } else if self.start.elapsed() < Duration::from_secs(70) {
                        ctx.send_viewport_cmd(
                            egui::ViewportCommand::Screenshot(Default::default()),
                        );
                        return;
                    }
                }
                println!("Neural native: {:?}", self.health);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
