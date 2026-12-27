//! The "Device Buffer" page.

use eframe::egui::{self, RichText};

use super::widgets::{card, heading, primary, secondary, tag, Tone};
use super::{App, Shared};
use crate::audio;

impl App {
    pub(super) fn buffer(&self, ui: &mut egui::Ui, shared: &mut Shared) {
        let mut settings = shared.settings;
        let devices: Vec<&audio::Device> =
            shared.devices.iter().filter(|d| settings.include_capture || !d.capture).collect();
        let locked = devices
            .iter()
            .filter(|d| matches!(shared.statuses.get(&d.id), Some(audio::Status::Locked)))
            .count();
        let summary = if settings.locked {
            format!("{locked} of {} devices locked", devices.len())
        } else {
            "Windows chooses the buffer size".to_owned()
        };
        heading(ui, "Device Buffer", &summary);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Frames");
                for preset in [128, 256, 480] {
                    ui.selectable_value(&mut settings.frames, preset, preset.to_string());
                }
                ui.add(egui::DragValue::new(&mut settings.frames).range(32..=4096).prefix("custom "));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = if settings.locked { secondary("Unlock") } else { primary("Lock all devices") };
                    if ui.add(button).clicked() {
                        settings.locked = !settings.locked;
                    }
                });
            });
        });
        for d in devices {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    tag(ui, if d.capture { "REC" } else { "OUT" }, Tone::Neutral);
                    let width = (ui.available_width() - 160.0).max(100.0);
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        ui.add(egui::Label::new(RichText::new(&d.name).strong()).truncate()).on_hover_text(&d.name);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match shared.statuses.get(&d.id) {
                            Some(audio::Status::Locked) => tag(ui, "Locked", Tone::Good),
                            Some(audio::Status::Starting) => tag(ui, "Starting…", Tone::Neutral),
                            Some(audio::Status::Busy) => tag(ui, "Held by another app", Tone::Warning)
                                .on_hover_text("Another program has locked a different period."),
                            Some(audio::Status::Failed(code)) => {
                                tag(ui, &format!("Error {code:#010x}"), Tone::Warning)
                            }
                            None => tag(ui, "Default", Tone::Neutral),
                        };
                    });
                });
                let ms = d.current as f32 * 1000.0 / d.rate.max(1) as f32;
                let supported = if d.min == d.max {
                    format!("{} only", d.min)
                } else {
                    format!("{}–{}", d.min, d.max)
                };
                let line = format!("Period {} frames ({ms:.1} ms)   ·   Supported {supported}", d.current);
                ui.label(RichText::new(line).small().weak());
            });
        }
        shared.update(settings);
    }
}
