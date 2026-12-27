//! The window.

mod buffer;
mod engine;
mod job;
mod resample;
mod settings;
mod widgets;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText};

use self::job::Job;
use crate::config::{Settings, Theme};
use crate::patch::State;
use crate::{audio, tray};

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Buffer,
    Resample,
    Settings,
}

#[derive(Default)]
struct Shared {
    page: Page,
    settings: Settings,
    devices: Vec<audio::Device>,
    statuses: HashMap<String, audio::Status>,
    states: Vec<State>,
    protected_off: bool,
    autostart: bool,
    dsound: State,
    xaudio: State,
}

impl Shared {
    fn update(&mut self, settings: Settings) {
        if settings != self.settings {
            self.settings = settings;
            settings.save();
        }
    }
}

pub struct App {
    shared: Arc<Mutex<Shared>>,
    window: isize,
    has_tray: bool,
    start_hidden: bool,
    audiodg_job: Job,
    dsound_job: Job,
    xaudio_job: Job,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool) -> Self {
        widgets::setup_style(&cc.egui_ctx);
        let window = tray::window(cc);
        tray::set_window_icon(window);
        let shared = Arc::new(Mutex::new(Shared { settings: Settings::load(), ..Default::default() }));
        engine::start(shared.clone(), window, cc.egui_ctx.clone());
        let commands = shared.clone();
        let has_tray = tray::create(window, cc.egui_ctx.clone(), move |command| {
            let mut shared = commands.lock().unwrap();
            match command {
                tray::Command::ToggleLock => {
                    let mut settings = shared.settings;
                    settings.locked = !settings.locked;
                    shared.update(settings);
                    tray::sync(settings.locked);
                }
                tray::Command::Settings => shared.page = Page::Settings,
            }
        });
        tray::sync(shared.lock().unwrap().settings.locked);
        App {
            shared,
            window,
            has_tray,
            start_hidden: start_hidden && has_tray,
            audiodg_job: Default::default(),
            dsound_job: Default::default(),
            xaudio_job: Default::default(),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // eframe shows the window after the first frame, so hide it on a later one.
        if self.start_hidden {
            if tray::visible(self.window) {
                tray::hide(self.window);
                self.start_hidden = false;
            }
            ui.ctx().request_repaint();
        }
        let close_to_tray = self.has_tray && self.shared.lock().unwrap().settings.close_to_tray;
        if close_to_tray && ui.ctx().input(|i| i.viewport().close_requested()) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            tray::hide(self.window);
        }
        let shared = self.shared.clone();
        let mut shared = shared.lock().unwrap();
        ui.ctx().set_theme(match shared.settings.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                for (page, title) in [(Page::Buffer, "Device Buffer"), (Page::Resample, "Resampling")] {
                    ui.selectable_value(&mut shared.page, page, RichText::new(title).size(15.0));
                }
                // Settings sits apart from the pages, at the right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Gear in the system icon font.
                    let gear = RichText::new("\u{E713}").size(18.0);
                    ui.selectable_value(&mut shared.page, Page::Settings, gear).on_hover_text("Settings");
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| match shared.page {
                Page::Buffer => self.buffer(ui, &mut shared),
                Page::Resample => self.resample(ui, &shared),
                Page::Settings => self.settings(ui, &mut shared),
            });
        });
        tray::sync(shared.settings.locked);
    }
}
