//! The settings page.

use eframe::egui::{self, RichText};

use super::widgets::{card, heading, option};
use super::{App, Shared};
use crate::config::{self, Theme};

impl App {
    pub(super) fn settings(&self, ui: &mut egui::Ui, shared: &mut Shared) {
        let mut settings = shared.settings;
        heading(ui, "Settings", "Startup, tray, devices and appearance");
        card(ui, |ui| {
            let mut autostart = shared.autostart;
            if option(ui, "Start with Windows", "Launch when you sign in.", true, &mut autostart) {
                config::set_autostart(autostart);
                shared.autostart = config::autostart();
            }
            ui.separator();
            option(ui, "Start in tray", "When started by Windows, do not open the window.", shared.autostart && self.has_tray, &mut settings.start_in_tray);
            ui.separator();
            option(ui, "Close to tray", "The close button keeps the app and its locks running. Quit from the tray menu.", self.has_tray, &mut settings.close_to_tray);
        });
        card(ui, |ui| {
            option(ui, "Include recording devices", "Windows shows the microphone as in use while it is locked.", true, &mut settings.include_capture);
        });
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Theme");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (theme, name) in Theme::ALL.iter().rev() {
                        ui.selectable_value(&mut settings.theme, *theme, *name);
                    }
                });
            });
        });
        let about = concat!("WinARF (Windows Audio Resample Fix) ", env!("CARGO_PKG_VERSION"));
        ui.label(RichText::new(about).small().weak());
        ui.label(RichText::new("Settings are saved in %APPDATA%\\winarf.ini").small().weak());
        shared.update(settings);
    }
}
