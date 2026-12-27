#![windows_subsystem = "windows"]

mod audio;
mod config;
mod patch;
mod service;
mod system;
mod tray;
mod ui;

use config::Settings;
use eframe::egui;
use patch::{audiodg, dsound, xaudio};
use windows::core::{w, HSTRING};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut start_hidden = false;
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--probe"] => {
            audio::init_com();
            std::process::exit(if audio::probe().is_ok() { 0 } else { 1 });
        }
        ["--patch", key, mode] => {
            if let Err(e) = audiodg::run(key, mode == "on") {
                unsafe { MessageBoxW(None, &HSTRING::from(e), w!("WinARF patch"), MB_ICONERROR) };
                std::process::exit(1);
            }
            return Ok(());
        }
        ["--dsound", mode] => {
            if let Err(e) = dsound::run(mode == "on") {
                unsafe { MessageBoxW(None, &HSTRING::from(e), w!("WinARF patch"), MB_ICONERROR) };
                std::process::exit(1);
            }
            return Ok(());
        }
        ["--xaudio", mode] => {
            if let Err(e) = xaudio::run(mode == "on") {
                unsafe { MessageBoxW(None, &HSTRING::from(e), w!("WinARF patch"), MB_ICONERROR) };
                std::process::exit(1);
            }
            return Ok(());
        }
        // Passed by the autostart entry.
        ["--tray"] => start_hidden = Settings::load().start_in_tray,
        _ => {}
    }
    if !tray::single_instance() {
        return Ok(());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([820.0, 620.0])
        .with_min_inner_size([700.0, 420.0])
        // Empty, so that eframe sets no icon of its own; the window uses the embedded one.
        .with_icon(egui::IconData::default());
    if start_hidden {
        viewport = viewport.with_position([-32000.0, -32000.0]).with_active(false);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "WinARF",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, start_hidden)))),
    )
}
