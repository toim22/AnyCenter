//! Visual theme derived from the AnyCenter mark: deep navy surfaces with neon accents.

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};

use anycenter_catalog::ThemeChoice;

pub const ACCENT: Color32 = Color32::from_rgb(56, 189, 248); // cyan
pub const ACCENT_2: Color32 = Color32::from_rgb(168, 85, 247); // violet
pub const SUCCESS: Color32 = Color32::from_rgb(46, 213, 150);
pub const WARNING: Color32 = Color32::from_rgb(245, 185, 66);
pub const DANGER: Color32 = Color32::from_rgb(255, 92, 138);

pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub weak: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: Color32::from_rgb(11, 14, 24),
            panel: Color32::from_rgb(15, 19, 32),
            card: Color32::from_rgb(21, 26, 43),
            card_hover: Color32::from_rgb(27, 33, 54),
            border: Color32::from_rgb(38, 45, 70),
            text: Color32::from_rgb(232, 236, 246),
            weak: Color32::from_rgb(140, 150, 178),
        }
    } else {
        Palette {
            bg: Color32::from_rgb(244, 246, 251),
            panel: Color32::from_rgb(236, 239, 247),
            card: Color32::WHITE,
            card_hover: Color32::from_rgb(248, 250, 255),
            border: Color32::from_rgb(214, 220, 234),
            text: Color32::from_rgb(20, 24, 38),
            weak: Color32::from_rgb(98, 108, 134),
        }
    }
}

fn visuals(dark: bool) -> Visuals {
    let p = palette(dark);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.extreme_bg_color = if dark { Color32::from_rgb(9, 11, 19) } else { Color32::WHITE };
    v.faint_bg_color = p.panel;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT.gamma_multiply(if dark { 0.35 } else { 0.25 });
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.override_text_color = Some(p.text);
    let r = CornerRadius::same(8);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.weak_bg_fill = p.card_hover;
    v.widgets.inactive.bg_fill = p.card_hover;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.hovered.weak_bg_fill = if dark { Color32::from_rgb(36, 44, 70) } else { Color32::from_rgb(226, 232, 246) };
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.6));
    v.widgets.active.weak_bg_fill = ACCENT.gamma_multiply(0.4);
    v
}

pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
    ctx.set_theme(match choice {
        ThemeChoice::System => egui::ThemePreference::System,
        ThemeChoice::Dark => egui::ThemePreference::Dark,
        ThemeChoice::Light => egui::ThemePreference::Light,
    });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.text_styles.insert(TextStyle::Heading, FontId::new(24.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

pub fn is_dark(ctx: &egui::Context) -> bool {
    ctx.style().visuals.dark_mode
}

/// Adds the bundled monospace font (Hack) as the last fallback of the proportional family,
/// so arrows and geometric shapes (← → ▾ ◆ ▦ ⋯) that Ubuntu and the emoji fonts lack still
/// draw instead of showing a missing-glyph box.
///
/// Then adds the Windows Chinese/Japanese font of `language` (Microsoft YaHei for every other
/// language) to the end of every family, so CJK text and the language list (中文, 日本語) draw.
pub fn install_fonts(ctx: &egui::Context, language: &str) {
    let mut fonts = egui::FontDefinitions::default();
    if fonts.font_data.contains_key("Hack") {
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            if !list.iter().any(|f| f == "Hack") {
                list.push("Hack".to_owned());
            }
        }
    }
    let (name, file) = crate::i18n::cjk_font(language);
    let windir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    if let Ok(bytes) = std::fs::read(windir.join("Fonts").join(file)) {
        let mut data = egui::FontData::from_owned(bytes);
        data.index = 1;
        fonts.font_data.insert(name.to_string(), std::sync::Arc::new(data));
        for list in fonts.families.values_mut() {
            list.push(name.to_string());
        }
    }
    ctx.set_fonts(fonts);
}
