//! Patches audiodg.exe, the Windows audio engine.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use windows::core::w;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

use super::{find, State};
use crate::system::{self, elevate, system_path};
use crate::service;

pub struct Feature {
    pub key: &'static str,
    pub description: &'static str,
    original: &'static [u8],
    patched: &'static [u8],
}

pub const FEATURES: &[Feature] = &[Feature {
    key: "src-quality",
    description: "Always convert sample rates with the highest quality filter (Kaiser sinc, half length 30).",
    // mov eax,[rsi+0xd0] ; mov [rbp-0x1c],eax  ->  mov eax,3 ; nop ; mov [rbp-0x1c],eax
    original: &[0x8b, 0x86, 0xd0, 0x00, 0x00, 0x00, 0x89, 0x45, 0xe4],
    patched: &[0xb8, 0x03, 0x00, 0x00, 0x00, 0x90, 0x89, 0x45, 0xe4],
}];

impl Feature {
    pub fn state(&self, data: &[u8]) -> State {
        match (find(data, self.original).len(), find(data, self.patched).len()) {
            (1, 0) => State::Original,
            (0, 1) => State::Patched,
            _ => State::Unsupported,
        }
    }

    pub fn apply(&self, data: &[u8], enable: bool) -> Option<Vec<u8>> {
        let (from, to, expected) = if enable {
            (self.original, self.patched, State::Original)
        } else {
            (self.patched, self.original, State::Patched)
        };
        if self.state(data) != expected {
            return None;
        }
        let at = find(data, from)[0];
        let mut out = data.to_vec();
        out[at..at + to.len()].copy_from_slice(to);
        Some(out)
    }
}

pub fn protected_audio_disabled() -> bool {
    let mut value = 0u32;
    let mut size = 4u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Audio"),
            w!("DisableProtectedAudioDG"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    result.is_ok() && value == 1
}

/// Runs this program elevated to switch a feature, and waits for it.
pub fn request(key: &str, enable: bool) -> Result<bool, String> {
    elevate(&format!("--patch {key} {}", if enable { "on" } else { "off" }))
}

/// Puts `source` in place of audiodg.exe with the audio service stopped; rolls back if no
/// stream runs afterwards.
fn swap(source: &Path, was_original: bool) -> Result<(), String> {
    let target = system_path("audiodg.exe");
    let previous = system::with_suffix(&target, ".prev");
    let audio = service::Audio::open().map_err(|e| format!("Cannot open the audio service: {e}"))?;
    let mut moved = false;
    let result = (|| -> Result<(), String> {
        audio.stop().map_err(|e| format!("Cannot stop the audio service: {e}"))?;
        system::take_ownership(&target).map_err(|e| format!("Cannot take ownership of audiodg.exe: {e}"))?;
        let _ = std::fs::remove_file(&previous);
        std::fs::rename(&target, &previous).map_err(|e| format!("Cannot move audiodg.exe: {e}"))?;
        moved = true;
        std::fs::rename(source, &target).map_err(|e| format!("Cannot replace audiodg.exe: {e}"))?;
        audio.start().map_err(|e| format!("Cannot start the audio service: {e}"))?;
        std::thread::sleep(Duration::from_secs(2));
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let probe = Command::new(exe).arg("--probe").status().map_err(|e| e.to_string())?;
        if !probe.success() {
            return Err("No audio stream after the swap".into());
        }
        Ok(())
    })();
    if result.is_err() {
        if moved {
            let _ = audio.stop();
            if target.exists() {
                let _ = std::fs::rename(&target, source);
            }
            let _ = std::fs::rename(&previous, &target);
            if was_original {
                let _ = system::lock_down(&target);
            }
        }
        let _ = audio.start();
    }
    result
}

/// The elevated half of `request`.
pub fn run(key: &str, enable: bool) -> Result<(), String> {
    let feature = FEATURES.iter().find(|f| f.key == key).ok_or("Unknown feature")?;
    let target = system_path("audiodg.exe");
    let current = std::fs::read(&target).map_err(|e| format!("Cannot read audiodg.exe: {e}"))?;
    let next = feature
        .apply(&current, enable)
        .ok_or("audiodg.exe is not in the expected state; nothing was changed")?;
    let pristine = |data: &[u8]| FEATURES.iter().all(|f| f.state(data) != State::Patched);

    // The untouched backup is preferred when it is byte-identical to the wanted result.
    let from_orig = std::fs::read(system_path("audiodg.exe.orig")).is_ok_and(|orig| orig == next);
    if !from_orig {
        std::fs::write(system_path("audiodg.exe.new"), &next).map_err(|e| format!("Write failed: {e}"))?;
    }

    let orig = system_path("audiodg.exe.orig");
    let staged = system_path("audiodg.exe.new");
    let was_original = pristine(&current);
    swap(if from_orig { &orig } else { &staged }, was_original)
        .map_err(|e| format!("The operation failed and was rolled back.\n{e}"))?;

    let previous = system_path("audiodg.exe.prev");
    if was_original {
        let _ = std::fs::remove_file(&orig);
        std::fs::rename(&previous, &orig).map_err(|e| format!("Cannot keep the backup: {e}"))?;
    } else {
        let _ = std::fs::remove_file(&previous);
    }
    if pristine(&next) {
        // The file is already restored; failing to tighten its permissions does not undo that.
        let _ = system::lock_down(&target);
        let _ = std::fs::remove_file(&orig);
    }
    let _ = std::fs::remove_file(&staged);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_round_trips() {
        let feature = &FEATURES[0];
        let original = [&[1, 2][..], feature.original, &[3]].concat();
        assert_eq!(feature.state(&original), State::Original);
        let patched = feature.apply(&original, true).unwrap();
        assert_eq!(feature.state(&patched), State::Patched);
        assert_eq!(feature.apply(&patched, false).unwrap(), original);
        assert!(feature.apply(&patched, true).is_none());
    }

    #[test]
    fn ambiguous_or_missing_pattern_is_unsupported() {
        let feature = &FEATURES[0];
        assert_eq!(feature.state(&[0; 32]), State::Unsupported);
        assert_eq!(feature.state(&[feature.original, feature.original].concat()), State::Unsupported);
    }
}
