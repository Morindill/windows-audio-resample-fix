use std::path::PathBuf;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [(Theme, &'static str); 3] = [(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")];

    fn key(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Settings {
    pub theme: Theme,
    pub frames: u32,
    pub include_capture: bool,
    pub locked: bool,
    pub close_to_tray: bool,
    pub start_in_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::System,
            frames: 256,
            include_capture: false,
            locked: false,
            close_to_tray: true,
            start_in_tray: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("winarf.ini"))
}

impl Settings {
    pub fn load() -> Settings {
        let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        Settings::parse(&text)
    }

    fn parse(text: &str) -> Settings {
        let mut settings = Settings::default();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "theme" => {
                    if let Some((theme, _)) = Theme::ALL.iter().find(|(t, _)| t.key() == value) {
                        settings.theme = *theme;
                    }
                }
                "frames" => settings.frames = value.parse().unwrap_or(settings.frames),
                "include_capture" => settings.include_capture = value == "true",
                "locked" => settings.locked = value == "true",
                "close_to_tray" => settings.close_to_tray = value == "true",
                "start_in_tray" => settings.start_in_tray = value == "true",
                _ => {}
            }
        }
        settings
    }

    fn format(&self) -> String {
        format!(
            "theme={}\nframes={}\ninclude_capture={}\nlocked={}\nclose_to_tray={}\nstart_in_tray={}\n",
            self.theme.key(), self.frames, self.include_capture, self.locked, self.close_to_tray, self.start_in_tray
        )
    }

    pub fn save(&self) {
        if let Some(path) = path() {
            let _ = std::fs::write(path, self.format());
        }
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("WinARF");

fn autostart_command() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\" --tray", exe.display())
}

/// Whether Windows starts this exe at sign-in.
pub fn autostart() -> bool {
    let mut buffer = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    let length = buffer.iter().position(|&c| c == 0).unwrap_or(0);
    result.is_ok() && String::from_utf16_lossy(&buffer[..length]) == autostart_command()
}

pub fn set_autostart(enable: bool) {
    unsafe {
        if enable {
            let command = HSTRING::from(autostart_command());
            let bytes = (command.len() as u32 + 1) * 2;
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(command.as_ptr() as *const _),
                bytes,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let settings = Settings {
            theme: Theme::Light,
            frames: 128,
            include_capture: true,
            locked: true,
            close_to_tray: false,
            start_in_tray: false,
        };
        assert!(Settings::parse(&settings.format()) == settings);
        assert!(Settings::parse("garbage") == Settings::default());
    }
}
