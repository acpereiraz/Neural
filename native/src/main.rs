#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use eframe::egui::{self, Align2, Color32, FontId, RichText, Stroke, Vec2, pos2};
use neural::cli::{self, Health, PROVIDERS};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const ACCENT: Color32 = Color32::from_rgb(170, 174, 250);
const BG: Color32 = Color32::from_rgb(16, 17, 22);
const MUTED: Color32 = Color32::from_rgb(190, 193, 206);
const GREEN: Color32 = Color32::from_rgb(103, 210, 140);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280., 820.])
            .with_min_inner_size([960., 600.]),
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
    welcome: bool,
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
        ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self {
            health: [Health::Checking; 3],
            results: mpsc::channel().1,
            cancel: Arc::default(),
            folder: None,
            welcome: true,
            smoke: std::env::args().any(|a| a == "--smoke"),
            start: Instant::now(),
            wave: welcome_texture(ctx),
        };
        app.check(ctx);
        app
    }
    fn check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        self.results = rx;
        self.health.fill(Health::Checking);
        for (i, (key, _)) in PROVIDERS.iter().enumerate() {
            let spec = cli::defaults()["warriors"][key].clone();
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
                FontId::proportional(size),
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
                Stroke::new(10_f32, ACCENT),
            );
        }
        label(255., 86., "Boas-vindas ao Neural", 30., white, center);
        label(
            255.,
            119.,
            "Conecte suas IAs e escolha a pasta do projeto.",
            15.,
            MUTED,
            center,
        );
        label(0., 168., "Conexões", 16., white, left);
        let button = |ui: &mut egui::Ui, a, b, text: &str| {
            ui.put(
                egui::Rect::from_min_size(pos2(x + a, y + b - 15.), Vec2::new(120., 30.)),
                egui::Button::new(RichText::new(text).size(14.).color(ACCENT)).frame(false),
            )
            .clicked()
        };
        if !self.health.contains(&Health::Checking) && button(ui, 390., 168., "Verificar agora") {
            self.check(ui.ctx());
        }
        for (i, (_, name)) in PROVIDERS.iter().enumerate() {
            let v = 209. + i as f32 * 42.;
            label(
                20.,
                v,
                ["✦", "✳", "</>"][i],
                18.,
                [ACCENT, Color32::from_rgb(232, 130, 90), white][i],
                center,
            );
            label(48., v, name, 14., white, left);
            let (glyph, text, color) = match self.health[i] {
                Health::Checking => ("…", "Verificando", ACCENT),
                Health::Ready => ("✓", "Conectado", GREEN),
                Health::Missing => ("⊘", "Não instalado", MUTED),
                Health::Offline => ("⊘", "Desconectado", MUTED),
                Health::Timeout => ("!", "Sem resposta", MUTED),
            };
            label(191., v, glyph, 16., color, center);
            label(210., v, text, 14., white, left);
        }
        label(0., 344., "Pasta do projeto", 16., white, left);
        let folder = self
            .folder
            .as_ref()
            .map(|f| f.display().to_string())
            .unwrap_or_else(|| "Nenhuma pasta escolhida ainda.".to_owned());
        p.with_clip_rect(egui::Rect::from_min_size(
            pos2(x, y + 363.),
            Vec2::new(378., 38.),
        ))
        .text(
            pos2(x + 8., y + 382.),
            left,
            folder,
            FontId::proportional(14.),
            MUTED,
        );
        if button(ui, 390., 382., "Escolher pasta")
            && let Some(dir) = rfd::FileDialog::new().pick_folder()
        {
            self.folder = Some(dir);
        }
        ui.add_enabled_ui(self.folder.is_some(), |ui| {
            if ui
                .put(
                    egui::Rect::from_min_size(pos2(x, y + 418.), Vec2::new(510., 42.)),
                    egui::Button::new(RichText::new("Criar projeto  →").size(15.).color(BG))
                        .fill(ACCENT),
                )
                .clicked()
            {
                self.welcome = false;
            }
        });
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        for (i, status) in self.results.try_iter() {
            self.health[i] = status;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ctx, |ui| {
                if self.welcome {
                    self.welcome(ui);
                } else if let Some(dir) = &self.folder {
                    ui.heading(dir.display().to_string());
                    if ui.button("Escolher outra pasta").clicked() {
                        self.welcome = true;
                    }
                }
            });
        if self.smoke {
            ctx.request_repaint_after(Duration::from_millis(200));
            if !self.health.contains(&Health::Checking)
                || self.start.elapsed() > Duration::from_secs(65)
            {
                println!("Neural native: {:?}", self.health);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
