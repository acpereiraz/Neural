mod scene;
use crate::{
    i18n::t,
    theme::{accent, green, muted},
};
use eframe::egui::{
    self, Align2, Color32 as Color, FontId, Pos2, Rect, RichText, Stroke, pos2, vec2,
};
use neural::brain::Graph;
use scene::{Camera, Scene};
use serde_json::Value;
use std::time::Duration;

pub enum Action {
    Chat,
    Review(String),
}
#[derive(Default)]
pub struct Brain {
    graph: Graph,
    scene: Option<Scene>,
    camera: Camera,
    all: bool,
    list: bool,
    still: bool,
    selected: Option<usize>,
    attempt: Option<usize>,
    key: Option<(usize, String)>,
}
fn label(status: &str) -> &'static str {
    match status {
        "run" => t("Trabalhando"),
        "ok" => t("Concluído"),
        "escalate" => t("Escalado"),
        "blocked" => t("Aguardando"),
        "quota" => t("Sem saldo"),
        "auth" => t("Login necessário"),
        "missing" => t("CLI ausente"),
        "error" | "fail" => t("Falha"),
        "timeout" => t("Sem resposta"),
        "unverified" => t("Sem verificação"),
        "cancelled" => t("Cancelado"),
        "interrupted" => t("Interrompido"),
        "review" => t("Revisando"),
        "partial" => t("Parcial"),
        _ => t("Disponível"),
    }
}
fn name(cfg: &Value, id: usize) -> &str {
    if id == 0 {
        return t("Orquestrador");
    }
    cfg["tiers"][(id - 1) / 3]["agents"][(id - 1) % 3]["name"]
        .as_str()
        .unwrap_or(t("Agente"))
}
fn provider(cfg: &Value, id: usize) -> &str {
    let id = if id == 0 {
        &cfg["orchestrator"]["warrior"]
    } else {
        &cfg["tiers"][(id - 1) / 3]["warrior"]
    };
    match id.as_str() {
        Some("gemini") => "Gemini",
        Some("chatgpt") => "Codex",
        Some("claude") => "Claude",
        _ => "Neural",
    }
}
fn tint(cfg: &Value, id: usize, state: &str) -> Color {
    if id == 0 {
        return Color::from_rgb(214, 212, 255);
    }
    match state {
        "run" | "review" => Color::from_rgb(208, 112, 255),
        "ok" => Color::from_rgb(47, 224, 207),
        "escalate" => Color::from_rgb(255, 164, 64),
        "blocked" | "quota" | "auth" | "missing" => Color::from_rgb(240, 180, 60),
        "error" | "timeout" | "unverified" | "fail" => Color::from_rgb(255, 90, 106),
        "cancelled" | "interrupted" => muted(),
        _ => match provider(cfg, id) {
            "Gemini" => Color::from_rgb(123, 147, 255),
            "Codex" => Color::from_rgb(55, 211, 181),
            _ => Color::from_rgb(232, 130, 90),
        },
    }
}
fn status(graph: &Graph, id: usize) -> &str {
    graph.latest(id).map_or("idle", |s| {
        if s.state == "run" && s.role == "review" {
            "review"
        } else {
            &s.state
        }
    })
}

impl Brain {
    pub fn invalidate(&mut self) {
        self.key = None;
    }
    pub fn set_full(&mut self, full: bool) {
        self.all = full;
    }
    fn pick(&mut self, id: usize) {
        self.selected = Some(id);
        self.attempt = None;
    }
    fn update(&mut self, events: &[Value]) {
        let key = (
            events.len(),
            events
                .last()
                .and_then(|e| e["run"].as_str())
                .unwrap_or("")
                .to_string(),
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        let graph = Graph::replay(events);
        if self.graph.run != graph.run {
            self.selected = None;
            self.attempt = None;
        }
        self.graph = graph;
        if self.graph.steps.is_empty() {
            self.all = true;
        }
    }
    fn inspector(&mut self, ui: &mut egui::Ui, cfg: &Value, id: usize) -> Option<Action> {
        let mut action = None;
        ui.add_space(14.);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(match provider(cfg, id) {
                    "Claude" => "✳",
                    "Gemini" => "✦",
                    _ => "</>",
                })
                .size(22.)
                .color(tint(cfg, id, "idle")),
            );
            ui.heading(name(cfg, id));
        });
        let choices = self
            .graph
            .steps
            .iter()
            .enumerate()
            .filter(|(_, a)| a.node == id)
            .collect::<Vec<_>>();
        let step = self
            .attempt
            .and_then(|n| self.graph.steps.get(n))
            .filter(|s| s.node == id)
            .or_else(|| self.graph.latest(id));
        let st = step.map_or("idle", |a| {
            if a.role == "review" && a.state == "run" {
                "review"
            } else {
                &a.state
            }
        });
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(8., 8.), egui::Sense::hover());
            ui.painter()
                .circle_filled(r.center(), 4., tint(cfg, id, st));
            ui.label(label(st));
        });
        ui.separator();
        ui.colored_label(
            muted(),
            format!(
                "{} · {} {}",
                provider(cfg, id),
                t("Nível"),
                if id == 0 {
                    "1–9".into()
                } else {
                    id.to_string()
                }
            ),
        );
        if let Some(s) = step {
            if choices.len() > 1 {
                ui.add_space(8.);
                for (i, a) in choices {
                    let part = a
                        .part
                        .map(|n| format!("{} {} · ", t("Parte"), n + 1))
                        .unwrap_or_default();
                    if ui
                        .selectable_label(
                            std::ptr::eq(a, s),
                            format!(
                                "{part}{} {} · {}",
                                t("Tentativa"),
                                a.number,
                                label(&a.state)
                            ),
                        )
                        .clicked()
                    {
                        self.attempt = Some(i);
                    }
                }
            }
            for &source in &s.from {
                let src = self.graph.steps[source].node;
                if src != id {
                    ui.label(RichText::new(t("Recebido de")).color(muted()));
                    if ui.link(name(cfg, src)).clicked() {
                        self.selected = Some(src);
                        self.attempt = Some(source);
                    }
                }
            }
            if let Some(tokens) = s.tokens {
                ui.label(format!("{tokens} tokens"));
            }
            if s.cached > 0 {
                ui.colored_label(muted(), format!("{} {}", s.cached, t("em cache")));
            }
            if let Some(ms) = s.ms {
                ui.label(format!("{:.1} s", ms as f64 / 1000.));
            }
            if !s.tool.is_empty() {
                ui.separator();
                ui.label(&s.tool);
                ui.monospace(&s.target);
            }
            if let Some(ok) = s.verified {
                ui.colored_label(
                    if ok { green() } else { crate::theme::red() },
                    if ok {
                        t("Testes passaram")
                    } else {
                        t("Falha nos testes")
                    },
                );
            }
            if !s.error.is_empty() {
                ui.colored_label(crate::theme::red(), &s.error);
            }
            ui.separator();
            if self.graph.changed.contains(&s.run) && ui.button(t("Revisar alterações")).clicked()
            {
                action = Some(Action::Review(s.run.clone()));
            }
        }
        if ui.button(t("Abrir conversa")).clicked() {
            action = Some(Action::Chat);
        }
        ui.add_space(14.);
        ui.collapsing(t("Selecionar agente"), |ui| {
            for node in 0..10 {
                if ui.selectable_label(id == node, name(cfg, node)).clicked() {
                    self.all |= self.graph.latest(node).is_none();
                    self.pick(node);
                }
            }
        });
        action
    }
    pub fn show(&mut self, ctx: &egui::Context, cfg: &Value, events: &[Value]) -> Option<Action> {
        self.update(events);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return Some(Action::Chat);
        }
        let mut id = self
            .selected
            .or_else(|| self.graph.steps.last().map(|s| s.node))
            .unwrap_or(0);
        let direction = ctx.input(|i| {
            if i.key_pressed(egui::Key::ArrowRight) {
                1
            } else if i.key_pressed(egui::Key::ArrowLeft) {
                9
            } else {
                0
            }
        });
        if direction != 0 {
            for _ in 0..10 {
                id = (id + direction) % 10;
                if self.all || self.graph.latest(id).is_some() {
                    self.pick(id);
                    break;
                }
            }
        }
        let mut action = None;
        egui::SidePanel::right("brain-inspector")
            .default_width(226.)
            .width_range(187.0..=370.)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| action = self.inspector(ui, cfg, id));
            });
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(Color::from_rgb(4, 6, 12))
                    .inner_margin(14),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.heading("Brain");
                    ui.separator();
                    if ui
                        .selectable_label(!self.all, t("Execução atual"))
                        .clicked()
                    {
                        self.all = false;
                        if self.graph.latest(id).is_none() {
                            self.selected = None;
                            self.attempt = None;
                        }
                    }
                    ui.selectable_value(&mut self.all, true, t("Rede completa"));
                    ui.toggle_value(&mut self.list, t("Lista"));
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(if self.graph.task.is_empty() {
                            t("Nenhuma execução neste projeto")
                        } else {
                            &self.graph.task
                        })
                        .color(muted()),
                    )
                    .truncate(),
                );
                egui::TopBottomPanel::bottom("brain-controls")
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut self.still, t("Reduzir movimento"));
                            if ui.button(t("Centralizar")).clicked() {
                                self.camera = Camera::default();
                            }
                            ui.colored_label(muted(), t("Arraste para girar · Role para ampliar"));
                        });
                    });
                let rect = ui.available_rect_before_wrap();
                if self.list || rect.width() < 430. || rect.height() < 300. {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for i in 0..10 {
                            if !self.all && self.graph.latest(i).is_none() {
                                continue;
                            }
                            let st = status(&self.graph, i);
                            if ui
                                .selectable_label(
                                    i == id,
                                    RichText::new(format!("{}   ·   {}", name(cfg, i), label(st)))
                                        .color(tint(cfg, i, st)),
                                )
                                .clicked()
                            {
                                self.pick(i);
                            }
                        }
                    });
                } else {
                    self.draw(ui, cfg, id, rect);
                }
            });
        action
    }
    fn draw(&mut self, ui: &mut egui::Ui, cfg: &Value, id: usize, rect: Rect) {
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let p = ui.painter_at(rect);
        if response.dragged() {
            let d = response.drag_delta();
            self.camera.yaw = (self.camera.yaw - d.x * 0.006).clamp(-0.6, 0.6);
            self.camera.pitch = (self.camera.pitch + d.y * 0.006).clamp(0.42, 0.92);
        }
        if response.double_clicked() {
            self.camera = Camera::default();
        }
        if response.hovered() {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            self.camera.zoom = (self.camera.zoom * (delta * 0.002).exp()).clamp(0.79, 1.76);
        }
        let animated = !self.still && ui.input(|i| i.focused);
        let clock = if animated {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
            ui.input(|i| i.time as f32)
        } else {
            0.
        };
        let view = self.camera.project(rect);
        let nodes: [Pos2; 10] = std::array::from_fn(|i| view.node(i));
        let colors: [Color; 10] = std::array::from_fn(|i| tint(cfg, i, status(&self.graph, i)));
        let lights = std::array::from_fn(|i| {
            if self.graph.latest(i).is_some() {
                Some(colors[i])
            } else if self.all {
                Some(colors[i].gamma_multiply(0.66))
            } else {
                None
            }
        });
        let scene = self.scene.get_or_insert_with(|| Scene::new(ui.ctx()));
        scene.terrain(&p, &view, clock, lights);
        let mut overlay = scene.overlay();
        for &(a, b) in &self.graph.edges {
            let src = &self.graph.steps[a];
            let dst = &self.graph.steps[b];
            let runner = animated.then_some((clock * 0.23).fract());
            scene::trail(
                &mut overlay,
                &view,
                (src.node, dst.node),
                (
                    tint(cfg, src.node, &src.state),
                    tint(cfg, dst.node, &dst.state),
                ),
                runner,
            );
        }
        let mut labels = Vec::new();
        let mut hover = None;
        let pointer = response.hover_pos();
        for i in 0..10 {
            let pos = nodes[i];
            if !rect.contains(pos) {
                continue;
            }
            if lights[i].is_none() {
                p.circle_stroke(pos, 4., Stroke::new(1_f32, Color::from_gray(125)));
                continue;
            }
            if pointer.is_some_and(|pt| pt.distance(pos) < 14.) {
                hover = Some(i);
            }
            let active = self.graph.latest(i).is_some();
            let pulse = if status(&self.graph, i) == "run" {
                1. + 0.21 * (clock * 4.).sin()
            } else {
                1.
            };
            let radius = if active { 6.5 } else { 4. };
            let c = colors[i];
            scene::sprite(
                &mut overlay,
                pos,
                if active { 63. * pulse } else { 29. },
                Color::from_rgb_additive(c.r() / 2, c.g() / 2, c.b() / 2),
            );
            scene::sprite(
                &mut overlay,
                pos,
                radius * 2.8,
                Color::from_rgb_additive(c.r(), c.g(), c.b()),
            );
            p.circle_filled(pos, radius, c);
            if i == id {
                p.circle_stroke(pos, radius + 6., Stroke::new(1.6_f32, c));
            }
            if active {
                p.circle_filled(pos, 2.6, Color::WHITE);
            }
        }
        p.add(overlay);
        // Place active labels first. Score alternatives against existing labels and the node markers.
        let mut order: Vec<_> = (0..10)
            .filter(|&i| lights[i].is_some() && rect.contains(nodes[i]))
            .collect();
        order.sort_by_key(|&i| (i != id, self.graph.latest(i).is_none()));
        let compact = rect.width() < 710.;
        for i in order {
            let pos = nodes[i];
            let st = status(&self.graph, i);
            let title = name(cfg, i);
            let meta = format!(
                "{} · {}",
                provider(cfg, i),
                if i == 0 {
                    "1–9".to_owned()
                } else {
                    format!("{} {i}", t("Nível"))
                }
            );
            let name_font = FontId::new(
                if compact { 14. } else { 16. },
                egui::FontFamily::Name("semibold".into()),
            );
            let title_width = p
                .layout_no_wrap(title.into(), name_font.clone(), Color::WHITE)
                .size()
                .x;
            let size = vec2(
                title_width.max(if compact { 86. } else { 103. }) + 6.,
                if compact { 46. } else { 52. },
            );
            let area = position(rect, pos, size, &labels, &nodes);
            labels.push(area);
            if pointer.is_some_and(|pt| area.contains(pt)) {
                hover = Some(i);
            }
            let edge = area.clamp(pos);
            p.line_segment(
                [pos + (edge - pos).normalized() * 9., edge],
                Stroke::new(0.9_f32, Color::from_white_alpha(130)),
            );
            let mut shade = scene.overlay();
            shade.add_rect_with_uv(
                Rect::from_center_size(area.center(), area.size() * 2.1),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color::from_black_alpha(222),
            );
            p.add(shade);
            let point = area.min + vec2(3., 0.);
            let icon = match st {
                "ok" if i > 0 => "✓",
                "escalate" => "↑",
                _ => "",
            };
            if !icon.is_empty() {
                p.text(
                    point + vec2(title_width + 4., 0.),
                    Align2::LEFT_TOP,
                    icon,
                    FontId::proportional(14.),
                    colors[i],
                );
            }
            for (offset, txt, font, color) in [
                (0., title, name_font, Color::WHITE),
                (
                    if compact { 16. } else { 19. },
                    meta.as_str(),
                    FontId::proportional(if compact { 11. } else { 12. }),
                    muted(),
                ),
                (
                    if compact { 30. } else { 34. },
                    label(st),
                    FontId::proportional(if compact { 11. } else { 12. }),
                    colors[i],
                ),
            ] {
                let at = point + vec2(0., offset);
                p.text(
                    at + vec2(0., 1.),
                    Align2::LEFT_TOP,
                    txt,
                    font.clone(),
                    Color::BLACK,
                );
                p.text(at, Align2::LEFT_TOP, txt, font, color);
            }
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(if hover.is_some() {
                egui::CursorIcon::PointingHand
            } else if response.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        if response.clicked()
            && let Some(i) = hover
        {
            self.pick(i);
        }
        if !self.all {
            p.text(
                rect.left_bottom() + vec2(0., -5.),
                Align2::LEFT_BOTTOM,
                format!(
                    "→  {}        ○  {}",
                    t("Percurso da tarefa"),
                    t("Agente disponível")
                ),
                FontId::proportional(13.),
                accent(),
            );
        }
    }
}

fn position(rect: Rect, pos: Pos2, size: egui::Vec2, taken: &[Rect], nodes: &[Pos2]) -> Rect {
    let mut best = (f32::MAX, Rect::NOTHING);
    for y in [
        -size.y - 32.,
        -size.y - 10.,
        16.,
        -size.y * 0.5,
        -size.y - 72.,
        52.,
        -size.y - 115.,
        98.,
    ] {
        for x in [14., -size.x - 14., -size.x * 0.5, 40., -size.x - 40.] {
            let at = pos + vec2(x, y);
            let anchor = pos2(
                at.x.clamp(rect.min.x, rect.max.x - size.x),
                at.y.clamp(rect.min.y, rect.max.y - size.y),
            );
            let candidate = Rect::from_min_size(anchor, size);
            let overlap = taken
                .iter()
                .filter(|r| r.intersects(candidate.expand(3.)))
                .count();
            let hits = nodes
                .iter()
                .filter(|p| candidate.expand(12.).contains(**p))
                .count();
            let score = (overlap * 1000 + hits * 200) as f32
                + anchor.distance(at)
                + x.abs() * 0.05
                + y.abs() * 0.05
                + (candidate.distance_to_pos(pos) - 30.).abs();
            if score < best.0 {
                best = (score, candidate);
            }
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn camera_selection_and_limits() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(
            egui::FontFamily::Name("semibold".into()),
            fonts.families[&egui::FontFamily::Proportional].clone(),
        );
        ctx.set_fonts(fonts);
        let cfg = neural::cli::defaults();
        let mut brain = Brain {
            all: true,
            still: true,
            ..Default::default()
        };
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(850., 630.));
        let position = brain.camera.project(rect).node(6);
        let frame = |brain: &mut Brain, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| brain.draw(ui, &cfg, 0, rect));
            });
        };
        let press = |pressed| egui::Event::PointerButton {
            pos: position,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        frame(&mut brain, vec![]);
        frame(
            &mut brain,
            vec![egui::Event::PointerMoved(position), press(true)],
        );
        frame(&mut brain, vec![press(false)]);
        assert_eq!(brain.selected, Some(6));
        frame(&mut brain, vec![press(true)]);
        frame(
            &mut brain,
            vec![egui::Event::PointerMoved(position + vec2(210., 150.))],
        );
        assert_eq!(brain.camera.yaw, -0.6);
        assert_eq!(brain.camera.pitch, 0.92);
        assert_eq!(brain.selected, Some(6));
    }
    #[test]
    fn selection_resets_on_new_task_and_idle_nodes_are_visible() {
        let mut brain = Brain::default();
        brain.update(&[]);
        assert!(brain.all);
        brain.pick(8);
        brain.update(&[
            json!({"type":"task","run":"r"}),
            json!({"type":"dispatch","run":"r","level":1}),
        ]);
        assert_eq!(brain.selected, None);
        brain.pick(1);
        brain.update(&[
            json!({"type":"task","run":"r"}),
            json!({"type":"dispatch","run":"r","level":1}),
            json!({"type":"result","run":"r","level":1,"status":"ok"}),
        ]);
        assert_eq!(brain.selected, Some(1));
        assert_eq!(status(&brain.graph, 1), "ok");
    }
}
