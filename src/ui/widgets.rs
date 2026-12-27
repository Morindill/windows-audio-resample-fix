//! Colors, style and the controls shared by the pages.

use eframe::egui::{self, Color32, RichText};

pub const ACCENT: Color32 = Color32::from_rgb(37, 99, 235);

/// The color of a status tag.
#[derive(Clone, Copy)]
pub enum Tone {
    Good,
    Warning,
    Neutral,
}

impl Tone {
    pub fn color(self, dark: bool) -> Color32 {
        match (self, dark) {
            (Tone::Good, true) => Color32::from_rgb(74, 222, 128),
            (Tone::Good, false) => Color32::from_rgb(21, 128, 61),
            (Tone::Warning, true) => Color32::from_rgb(251, 191, 36),
            (Tone::Warning, false) => Color32::from_rgb(180, 83, 9),
            (Tone::Neutral, true) => Color32::from_gray(160),
            (Tone::Neutral, false) => Color32::from_gray(95),
        }
    }
}

pub fn setup_style(ctx: &egui::Context) {
    // Device names may be in Chinese.
    if let Ok(font) = std::fs::read("C:\\Windows\\Fonts\\msyh.ttc") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("cjk".into(), egui::FontData::from_owned(font).into());
        if let Ok(segoe) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(segoe).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
        }
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push("cjk".into());
        }
        // Windows 11 and Windows 10 names of the system icon font.
        let icons = ["SegoeIcons.ttf", "segmdl2.ttf"]
            .iter()
            .find_map(|name| std::fs::read(format!("C:\\Windows\\Fonts\\{name}")).ok());
        if let Some(icons) = icons {
            fonts.font_data.insert("icons".into(), egui::FontData::from_owned(icons).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(1, "icons".into());
        }
        ctx.set_fonts(fonts);
    }
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 6.0);
        style.visuals.selection.bg_fill = ACCENT;
        style.visuals.selection.stroke.color = Color32::WHITE;
        for (text, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 14.0), (egui::TextStyle::Small, 12.0)] {
            style.text_styles.insert(text, egui::FontId::proportional(size));
        }
    });
    ctx.style_mut_of(egui::Theme::Dark, |style| style.visuals.panel_fill = Color32::from_gray(22));
    ctx.style_mut_of(egui::Theme::Light, |style| style.visuals.panel_fill = Color32::from_rgb(242, 244, 248));
}

pub fn heading(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(22.0).strong());
    ui.label(RichText::new(subtitle).weak());
    ui.add_space(6.0);
}

pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let fill = if ui.visuals().dark_mode { Color32::from_gray(32) } else { Color32::WHITE };
    egui::Frame::new()
        .fill(fill)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(10)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Columns justify their content; cards keep it left aligned.
            ui.vertical(add);
        });
}

/// A rounded status tag.
pub fn tag(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
    let color = tone.color(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| ui.label(RichText::new(text).small().color(color)))
        .response
}

pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .min_size(egui::vec2(150.0, 32.0))
}

/// The less prominent button, for undoing.
pub fn secondary(text: &str) -> egui::Button<'_> {
    egui::Button::new(text).min_size(egui::vec2(150.0, 32.0))
}

pub fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(40.0, 20.0), egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    let off = if ui.visuals().dark_mode { 70 } else { 190 };
    let fill = if *on { ACCENT } else { Color32::from_gray(off) };
    ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 7.0, Color32::WHITE);
    response
}

/// A settings row: title and description on the left, switch on the right.
pub fn option(ui: &mut egui::Ui, title: &str, description: &str, enabled: bool, on: &mut bool) -> bool {
    let mut changed = false;
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 60.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(title).strong());
                ui.label(RichText::new(description).small().weak());
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                changed = toggle(ui, on).changed();
            });
        });
    });
    changed
}
