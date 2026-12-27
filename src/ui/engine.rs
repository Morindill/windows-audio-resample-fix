//! The background thread that holds the locks and refreshes what the window shows.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;

use super::Shared;
use crate::patch::{audiodg, dsound, xaudio};
use crate::{audio, config, system, tray};

/// Owns the locks: keeps them in step with the settings and the devices present,
/// whether or not the window is shown.
pub fn start(shared: Arc<Mutex<Shared>>, window: isize, ctx: egui::Context) {
    thread::spawn(move || {
        audio::init_com();
        let mut locks: Vec<audio::Lock> = Vec::new();
        let mut applied = None;
        let mut refreshed = Instant::now();
        loop {
            let settings = shared.lock().unwrap().settings;
            if applied != Some(settings) || refreshed.elapsed() >= Duration::from_secs(1) {
                let devices = audio::list().unwrap_or_default();
                let wanted: HashMap<&str, (&audio::Device, u32)> = devices
                    .iter()
                    .filter(|d| settings.locked && (settings.include_capture || !d.capture))
                    .map(|d| (d.id.as_str(), (d, d.period_for(settings.frames))))
                    .collect();
                locks.retain(|l| wanted.get(l.id.as_str()).is_some_and(|w| w.1 == l.frames));
                for (id, (device, frames)) in &wanted {
                    if !locks.iter().any(|l| l.id == *id) {
                        locks.push(audio::Lock::start(device, *frames));
                    }
                }
                let data = std::fs::read(system::system_path("audiodg.exe")).unwrap_or_default();
                let states = audiodg::FEATURES.iter().map(|f| f.state(&data)).collect();
                let (protected_off, autostart) = (audiodg::protected_audio_disabled(), config::autostart());
                let dsound = dsound::state();
                let xaudio = xaudio::state();
                let mut shared = shared.lock().unwrap();
                shared.dsound = dsound;
                shared.xaudio = xaudio;
                shared.devices = devices;
                shared.states = states;
                shared.protected_off = protected_off;
                shared.autostart = autostart;
                applied = Some(settings);
                refreshed = Instant::now();
            }
            shared.lock().unwrap().statuses = locks.iter().map(|l| (l.id.clone(), l.status())).collect();
            if tray::visible(window) {
                ctx.request_repaint();
            }
            thread::sleep(Duration::from_millis(250));
        }
    });
}
