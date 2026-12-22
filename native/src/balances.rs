use crate::{
    i18n::t,
    theme::{accent, green, muted},
};
use eframe::egui::{self, Color32, RichText};
use neural::{
    cli::PROVIDERS,
    engine::{Engine, now},
    usage::{self, Book, Sample, State},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

#[derive(Default)]
struct Reader {
    job: Option<std::thread::JoinHandle<()>>,
    pending: Option<mpsc::Receiver<Option<Sample>>>,
    next: f64,
    failed: bool,
}
#[derive(Default)]
pub struct Balances {
    pub book: Arc<Mutex<Book>>,
    stop: Arc<AtomicBool>,
    readers: [Reader; 3],
    cache_at: f64,
    pub open: bool,
    stats: Option<neural::store::UsageTotals>,
    stats_at: f64,
}
impl Drop for Balances {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for r in &mut self.readers {
            if let Some(job) = r.job.take() {
                let _ = job.join();
            }
        }
    }
}
fn duration(seconds: f64) -> String {
    let m = (seconds / 60.).ceil() as u64;
    match m {
        0 => t("agora").into(),
        1..60 => format!("{m}m"),
        60..1440 => format!("{}h {:02}m", m / 60, m % 60),
        _ => format!("{}d {}h", m / 1440, m / 60 % 24),
    }
}
fn period(m: Option<u32>) -> String {
    match m {
        Some(300) => "5h".into(),
        Some(10080) => t("Semanal").into(),
        Some(1440) => t("Diário").into(),
        Some(v) => format!("{v}min"),
        None => t("Plano").into(),
    }
}
fn clock(t: f64) -> String {
    chrono::DateTime::from_timestamp(t as i64, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%d/%m %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
fn badge(s: State, active: u32) -> (&'static str, Color32, &'static str) {
    let warn = crate::theme::warn();
    match s {
        State::Priority => ("↑", accent(), t("Prioridade para tarefas de nível inicial")),
        State::Available => ("✓", green(), t("Disponível para o nível solicitado")),
        State::Preserve if active > 0 => ("↓", warn, t("Redistribuindo tarefas em execução")),
        State::Preserve => ("↓", warn, t("Preservando saldo até a renovação")),
        State::Paused => ("Ⅱ", warn, t("Pausa após limite da CLI")),
        State::Empty => ("×", warn, t("Saldo esgotado")),
        State::Unknown => ("?", muted(), t("Sem saldo recente para orientar a rota")),
    }
}
impl Balances {
    pub fn ready(&self) -> bool {
        self.readers.iter().all(|r| r.pending.is_none())
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        let at = now();
        if at >= self.cache_at {
            self.cache_at = at + 5.;
            if let Ok(sample) = usage::claude::cached() {
                self.book.lock().unwrap().merge("claude", sample);
            }
        }
        for ((name, _), reader) in PROVIDERS.into_iter().zip(&mut self.readers) {
            if let Some(rx) = &reader.pending {
                let result = match rx.try_recv() {
                    Ok(s) => s,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(_) => None,
                };
                reader.pending = None;
                reader.failed = result.is_none();
                reader.next = at
                    + if name != "claude" {
                        60.
                    } else if reader.failed {
                        30.
                    } else {
                        300.
                    };
                if let Some(sample) = result {
                    for reset in sample
                        .windows
                        .iter()
                        .filter_map(|w| w.reset)
                        .filter(|t| *t > at)
                    {
                        reader.next = reader
                            .next
                            .min((reset + 3.).max(at + if name == "claude" { 3. } else { 45. }));
                    }
                    self.book.lock().unwrap().merge(name, sample);
                }
            }
            if at >= reader.next {
                let (tx, rx) = mpsc::channel();
                reader.pending = Some(rx);
                let stop = self.stop.clone();
                let ctx = ctx.clone();
                reader.job = Some(std::thread::spawn(move || {
                    let _ = tx.send(usage::read(name, &stop).ok());
                    ctx.request_repaint();
                }));
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }
    pub fn sidebar(&mut self, ui: &mut egui::Ui, engine: &Engine) {
        let at = now();
        let preview = engine.preview(at);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 136.),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6., 4.);
                ui.style_mut()
                    .text_styles
                    .insert(egui::TextStyle::Small, egui::FontId::proportional(12.));
                if ui
                    .button(format!("{}   ›", t("Saldos dos planos")))
                    .clicked()
                {
                    self.open = true;
                }
                for ((name, label), reader) in PROVIDERS.into_iter().zip(&self.readers) {
                    let Some(i) = engine.config["tiers"]
                        .as_array()
                        .and_then(|ts| ts.iter().take(3).position(|t| t["warrior"] == name))
                    else {
                        continue;
                    };
                    let tier = preview.tiers[i];
                    let (icon, color, reason) = badge(preview.states[i], tier.active);
                    let cap = tier.capacity;
                    let response = ui
                        .horizontal(|ui| {
                            ui.strong(label);
                            ui.colored_label(color, icon).on_hover_text(reason);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if let Some(c) = cap {
                                        ui.strong(format!("{:.0}%", c.left));
                                        ui.small(format!(
                                            "{} · {}",
                                            period(c.minutes),
                                            c.reset.map(|t| duration(t - at)).unwrap_or_default()
                                        ));
                                    } else {
                                        ui.small(if reader.pending.is_some() {
                                            t("Consultando")
                                        } else {
                                            t("Sem leitura atual")
                                        });
                                    }
                                },
                            );
                        })
                        .response;
                    ui.add(
                        egui::ProgressBar::new(cap.map_or(0., |c| c.left as f32 / 100.))
                            .desired_height(3.)
                            .fill(if cap.is_some_and(|c| c.margin < 0.) {
                                crate::theme::warn()
                            } else {
                                accent()
                            }),
                    );
                    if response
                        .interact(egui::Sense::click())
                        .on_hover_text(reason)
                        .clicked()
                    {
                        self.open = true;
                    }
                }
            },
        );
    }
}
impl Balances {
    pub fn dialog(&mut self, ctx: &egui::Context, engine: &Engine, db: &neural::store::Store) {
        if !self.open {
            return;
        }
        let at = now();
        if at >= self.stats_at {
            self.stats_at = at + 10.;
            self.stats = db.daily_usage(at).ok();
        }
        let preview = engine.preview(at);
        let mut open = self.open;
        egui::Window::new(t("Saldos dos planos"))
            .open(&mut open)
            .collapsible(false)
            .default_size([530., 515.])
            .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
            .vscroll(true)
            .show(ctx, |ui| self.details(ui, engine, at, preview));
        self.open = open;
    }
    fn details(&mut self, ui: &mut egui::Ui, engine: &Engine, at: f64, preview: usage::Preview) {
        ui.style_mut()
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(12.));
        ui.spacing_mut().item_spacing.y = 5.;
        ui.horizontal(|ui| {
            ui.label(t("Saldo disponível · horários locais"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t("Atualizar")).clicked() {
                    for r in &mut self.readers {
                        r.next = 0.;
                    }
                }
            });
        });
        for ((name, label), reader) in PROVIDERS.into_iter().zip(&self.readers) {
            ui.separator();
            let Some(i) = engine.config["tiers"]
                .as_array()
                .and_then(|ts| ts.iter().take(3).position(|t| t["warrior"] == name))
            else {
                continue;
            };
            let tier = preview.tiers[i];
            let (icon, color, reason) = badge(preview.states[i], tier.active);
            ui.horizontal(|ui| {
                ui.heading(label);
                ui.colored_label(color, format!("{icon}  {reason}"));
                if reader.pending.is_some() {
                    ui.spinner();
                }
            });
            let route = preview.routes[i]
                .as_ref()
                .map(|r| {
                    let key = &engine.config["tiers"][(r.level as usize - 1) / 3]["warrior"];
                    PROVIDERS
                        .iter()
                        .find(|(n, _)| key == *n)
                        .map_or("—", |p| p.1)
                })
                .unwrap_or(t("Pausa"));
            let mut detail = format!(
                "{} {}–{} → {route}   ·   {} {}",
                t("Níveis"),
                i * 3 + 1,
                i * 3 + 3,
                tier.active,
                t("em execução")
            );
            if tier.paused_until > at {
                detail.push_str(&format!(
                    "   ·   {} {}",
                    t("pausa por"),
                    duration(tier.paused_until - at)
                ));
            } else if let Some(c) = tier.capacity {
                detail.push_str(&format!("   ·   {} {:+.1} p.p.", t("margem"), c.margin));
            }
            ui.small(detail).on_hover_text(t("Saldo restante menos a reserva para chegar à renovação. A rota automática também considera tarefas em execução."));
            if tier.paused_until > at && ui.button(t("Retirar pausa")).clicked() {
                // The route follows memory. A failed write only brings the pause back after a restart.
                let _ = engine.pause_until(i, 0.);
            }
            if reader.failed {
                ui.colored_label(
                    crate::theme::red(),
                    t("Consulta indisponível. Nova tentativa automática."),
                );
            }
            for (ts, w) in self.book.lock().unwrap().rows(name) {
                let expired = w.reset.is_some_and(|r| r <= at);
                let stale = at - ts >= if name == "claude" { 900. } else { 150. };
                let mut row = format!("{}  {}", w.group, period(w.minutes));
                if expired {
                    row.push_str(&format!("   ·   {}", t("aguardando renovação")));
                } else {
                    if let Some(left) = w.left {
                        row.push_str(&format!("   ·   {left:.1}%"));
                    } else {
                        row.push_str(&format!("   ·   {}", t("sem percentual")));
                    }
                    if let Some(r) = w.reset {
                        row.push_str(&format!("   ·   {}  ({})", duration(r - at), clock(r)));
                    }
                }
                if stale {
                    row.push_str(&format!("   ·   {}", t("desatualizado")));
                }
                ui.label(RichText::new(row.trim()).color(if stale || expired {
                    muted()
                } else {
                    crate::theme::text()
                }))
                .on_hover_text(format!("{} {}", t("Leitura de"), clock(ts)));
            }
            if let Some(stats) = &self.stats {
                let (tokens, calls, verified) = stats.get(name).copied().unwrap_or_default();
                ui.small(format!(
                    "{}   ·   {} tokens   ·   {verified}/{calls} {}",
                    t("Neural em 24h"),
                    tokens.map_or("—".into(), |n| n.to_string()),
                    t("chamadas verificadas")
                ));
            } else {
                ui.small(t("Histórico indisponível"));
            }
            ui.add_space(6.);
        }
    }
}
