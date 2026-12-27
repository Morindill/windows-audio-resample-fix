//! Patches audiodg.exe, the Windows audio engine.

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::core::w;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

use super::{find, State};
use crate::system::{elevate, system_path};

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

/// Swaps audiodg.exe with the audio service stopped; rolls back if no stream runs afterwards.
const SWAP: &str = r"
$ErrorActionPreference = 'Stop'
$t = Join-Path $env:windir 'System32\audiodg.exe'
$orig = $t + '.orig'; $prev = $t + '.prev'; $new = $t + '.new'
$src = if ($env:WARF_FROM_ORIG -eq '1') { $orig } else { $new }
$deps = @((Get-Service Audiosrv).DependentServices | Where-Object Status -eq 'Running')
function Lock-Down($p) {
    icacls $p /grant:r '*S-1-5-32-544:(RX)' | Out-Null
    icacls $p /setowner 'NT SERVICE\TrustedInstaller' | Out-Null
}
function Stop-Audio {
    Stop-Service Audiosrv -Force
    Get-Process audiodg -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 2
}
function Start-Audio {
    Start-Service Audiosrv
    $deps | ForEach-Object { Start-Service $_.Name }
}
$moved = $false
try {
    Stop-Audio
    takeown /f $t /a | Out-Null
    icacls $t /grant '*S-1-5-32-544:F' | Out-Null
    if (Test-Path $prev) { Remove-Item $prev -Force }
    Move-Item $t $prev
    $moved = $true
    Move-Item $src $t
    Start-Audio
    Start-Sleep 2
    $probe = Start-Process $env:WARF_EXE -ArgumentList '--probe' -Wait -PassThru
    if ($probe.ExitCode -ne 0) { throw 'no audio stream after the swap' }
} catch {
    [Console]::Error.WriteLine($_)
    if ($moved) {
        Stop-Audio
        if (Test-Path $t) { Move-Item $t $src -Force }
        Move-Item $prev $t
        if ($env:WARF_WAS_ORIGINAL -eq '1') { Lock-Down $t }
    }
    Start-Audio
    exit 1
}
if ($env:WARF_WAS_ORIGINAL -eq '1') {
    if (Test-Path $orig) { Remove-Item $orig -Force }
    Move-Item $prev $orig
} else {
    Remove-Item $prev -Force
}
if ($env:WARF_NOW_ORIGINAL -eq '1') {
    Lock-Down $t
    if (Test-Path $orig) { Remove-Item $orig -Force }
}
if (Test-Path $new) { Remove-Item $new -Force }
";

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

    let flag = |value: bool| if value { "1" } else { "0" };
    let output = Command::new(system_path("WindowsPowerShell\\v1.0\\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", SWAP])
        .env("WARF_EXE", std::env::current_exe().map_err(|e| e.to_string())?)
        .env("WARF_FROM_ORIG", flag(from_orig))
        .env("WARF_WAS_ORIGINAL", flag(pristine(&current)))
        .env("WARF_NOW_ORIGINAL", flag(pristine(&next)))
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("Cannot start PowerShell: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("The operation failed and was rolled back.\n{}", String::from_utf8_lossy(&output.stderr)))
    }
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
