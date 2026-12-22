//! Colors, theme and language chosen by the user.
use eframe::egui::{self, Color32, Theme, ThemePreference, Vec2};
use neural::{engine::Result, settings};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

static LIGHT: AtomicBool = AtomicBool::new(false);
fn pick(dark: (u8, u8, u8), light: (u8, u8, u8)) -> Color32 {
    let (r, g, b) = if LIGHT.load(Ordering::Relaxed) {
        light
    } else {
        dark
    };
    Color32::from_rgb(r, g, b)
}
pub fn accent() -> Color32 {
    pick((170, 174, 250), (76, 70, 190))
}
pub fn bg() -> Color32 {
    pick((16, 17, 22), (252, 252, 254))
}
pub fn muted() -> Color32 {
    pick((190, 193, 206), (84, 88, 102))
}
pub fn green() -> Color32 {
    pick((103, 210, 140), (20, 112, 58))
}
pub fn red() -> Color32 {
    pick((255, 128, 128), (176, 30, 44))
}
pub fn warn() -> Color32 {
    pick((245, 188, 85), (138, 84, 0))
}
pub fn text() -> Color32 {
    pick((228, 229, 235), (28, 30, 38))
}
/// The text color override would make a placeholder look like typed text.
pub fn hint(text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .color(pick((142, 146, 162), (98, 102, 118)))
        .italics()
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemePreference,
    /// Empty follows Windows.
    pub lang: String,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::Dark,
            lang: String::new(),
        }
    }
}
impl Prefs {
    pub fn load(home: &Path) -> Self {
        std::fs::read(home.join("interface.json"))
            .ok()
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, home: &Path) -> Result<()> {
        settings::write(&home.join("interface.json"), &serde_json::to_vec(self)?)
    }
    pub fn apply(&self, ctx: &egui::Context) {
        ctx.set_theme(self.theme);
        crate::i18n::set(&self.lang);
    }
}
/// Call once per frame, because Windows can change its theme at any time.
pub fn sync(ctx: &egui::Context) {
    LIGHT.store(ctx.theme() == Theme::Light, Ordering::Relaxed);
}
pub fn install(ctx: &egui::Context) {
    for theme in [Theme::Dark, Theme::Light] {
        LIGHT.store(theme == Theme::Light, Ordering::Relaxed);
        ctx.style_mut_of(theme, |style| {
            let v = &mut style.visuals;
            v.panel_fill = pick((19, 20, 24), (243, 244, 248));
            v.window_fill = v.panel_fill;
            v.extreme_bg_color = pick((28, 29, 34), (255, 255, 255));
            v.override_text_color = Some(text());
            v.selection.bg_fill = pick((61, 64, 100), (206, 207, 250));
            v.selection.stroke.color = accent();
            v.hyperlink_color = accent();
            v.widgets.inactive.weak_bg_fill = pick((37, 38, 44), (226, 228, 236));
            style.spacing.button_padding = Vec2::new(12., 7.);
            style.spacing.item_spacing = Vec2::new(8., 7.);
            for key in [egui::TextStyle::Body, egui::TextStyle::Button] {
                style
                    .text_styles
                    .insert(key, egui::FontId::proportional(14.));
            }
        });
    }
    sync(ctx);
}
/// The Brain is drawn on a dark scene, so its panels stay dark in every theme.
pub fn dark<T>(ctx: &egui::Context, draw: impl FnOnce() -> T) -> T {
    let light = LIGHT.swap(false, Ordering::Relaxed);
    if !light {
        return draw();
    }
    let own = ctx.style_of(Theme::Light);
    ctx.set_style_of(Theme::Light, ctx.style_of(Theme::Dark));
    let out = draw();
    ctx.set_style_of(Theme::Light, own);
    LIGHT.store(true, Ordering::Relaxed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(c: Color32) -> f32 {
        let f = |v: u8| {
            let v = f32::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }
    #[test]
    fn text_colors_have_enough_contrast_in_both_themes() {
        let ctx = egui::Context::default();
        install(&ctx);
        for theme in [Theme::Dark, Theme::Light] {
            LIGHT.store(theme == Theme::Light, Ordering::Relaxed);
            let v = ctx.style_of(theme).visuals.clone();
            for back in [bg(), v.panel_fill, v.extreme_bg_color] {
                for color in [accent(), muted(), green(), red(), warn(), text()] {
                    let (a, b) = (luminance(color), luminance(back));
                    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(ratio >= 4.5, "{theme:?} {color:?} on {back:?}: {ratio}");
                }
            }
        }
        LIGHT.store(false, Ordering::Relaxed);
    }
}
