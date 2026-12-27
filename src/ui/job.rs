//! An elevated operation started from the window.

use std::sync::{Arc, Mutex};
use std::thread;

use eframe::egui;

#[derive(Default)]
pub struct Job {
    busy: Arc<Mutex<bool>>,
    message: Arc<Mutex<String>>,
}

impl Job {
    pub fn busy(&self) -> bool {
        *self.busy.lock().unwrap()
    }

    /// What the last run reported; empty while running.
    pub fn message(&self) -> String {
        self.message.lock().unwrap().clone()
    }

    pub fn start(&self, ctx: egui::Context, work: impl FnOnce() -> Result<bool, String> + Send + 'static) {
        let (busy, message) = (self.busy.clone(), self.message.clone());
        *busy.lock().unwrap() = true;
        message.lock().unwrap().clear();
        thread::spawn(move || {
            *message.lock().unwrap() = match work() {
                Ok(true) => "Done.".into(),
                Ok(false) => "Not completed.".into(),
                Err(e) => e,
            };
            *busy.lock().unwrap() = false;
            ctx.request_repaint();
        });
    }
}
