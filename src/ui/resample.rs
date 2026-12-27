//! The "Resampling" page: the three system files that can be patched.

use eframe::egui::{self, RichText};

use super::job::Job;
use super::widgets::{card, heading, primary, secondary, tag, Tone};
use super::{App, Shared};
use crate::patch::{audiodg, State};
use crate::system;

struct Item<'a> {
    name: &'a str,
    file: &'a str,
    description: &'a str,
    note: &'a str,
}

/// One patch: what it is on the left, its state and button on the right.
/// Returns the wanted state when the button is clicked.
fn item(ui: &mut egui::Ui, item: Item, state: State, job: &Job) -> Option<bool> {
    let mut wanted = None;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 170.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(item.name).size(16.0).strong());
                    match state {
                        State::Patched => tag(ui, "Enabled", Tone::Good),
                        State::Original => tag(ui, "Original", Tone::Neutral),
                        State::Unsupported => tag(ui, "Unsupported version", Tone::Warning),
                    };
                });
                ui.label(item.description);
                ui.label(RichText::new(format!("{} · {}", item.file, item.note)).small().weak());
                let message = job.message();
                if !message.is_empty() {
                    ui.label(message);
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = job.busy();
                let enable = state != State::Patched;
                let button = if busy {
                    secondary("Working…")
                } else if enable {
                    primary("Enable")
                } else {
                    secondary("Restore original")
                };
                if ui.add_enabled(!busy && state != State::Unsupported, button).clicked() {
                    wanted = Some(enable);
                }
            });
        });
    });
    wanted
}

/// Starts the elevated process that switches a patch of system DLLs.
fn switch_dll(ui: &egui::Ui, job: &Job, switch: &str, enable: bool) {
    let arguments = format!("{switch} {}", if enable { "on" } else { "off" });
    job.start(ui.ctx().clone(), move || system::elevate(&arguments));
}

impl App {
    pub(super) fn resample(&self, ui: &mut egui::Ui, shared: &Shared) {
        heading(ui, "Resampling", "Use a high quality filter when Windows converts sample rates");
        let color = Tone::Warning.color(ui.visuals().dark_mode);
        ui.colored_label(
            color,
            "These modify system files and need administrator. Originals are kept. Anti-cheat in online games may reject them.",
        );
        for (feature, state) in audiodg::FEATURES.iter().zip(&shared.states) {
            let engine = Item {
                name: "Windows audio engine",
                file: "audiodg.exe",
                description: feature.description,
                note: "Restarts the audio service, so apps playing sound may need a restart.",
            };
            if let Some(enable) = item(ui, engine, *state, &self.audiodg_job) {
                let key = feature.key;
                self.audiodg_job.start(ui.ctx().clone(), move || audiodg::request(key, enable));
            }
        }
        if !shared.protected_off {
            ui.colored_label(
                color,
                "DisableProtectedAudioDG is not 1: a patched engine may fail to start (it will be rolled back).",
            );
        }
        let directsound = Item {
            name: "DirectSound",
            file: "dsound.dll",
            description: "Stops the drop to a low quality filter after 3 sounds or a pitch change. Uses more CPU.",
            note: "64-bit and 32-bit. Restart running programs.",
        };
        if let Some(enable) = item(ui, directsound, shared.dsound, &self.dsound_job) {
            switch_dll(ui, &self.dsound_job, "--dsound", enable);
        }
        let xaudio = Item {
            name: "XAudio2",
            file: "XAudio2_9.dll",
            description: "Resamples with a 60-tap Kaiser sinc instead of linear interpolation. Adds 30 samples of delay and uses more CPU.",
            note: "64-bit only, adds xasrc.dll. Restart running programs.",
        };
        if let Some(enable) = item(ui, xaudio, shared.xaudio, &self.xaudio_job) {
            switch_dll(ui, &self.xaudio_job, "--xaudio", enable);
        }
    }
}
