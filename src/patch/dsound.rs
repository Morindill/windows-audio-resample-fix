//! Patches the system dsound.dll so it never switches to the low quality resampler.

use std::path::PathBuf;

use super::{find, State};
use crate::system;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Arch {
    X86,
    X64,
}

type Site = (&'static [u8], &'static [u8]);

impl Arch {
    /// (original, patched): EnableAPLResampler skips its work, and the other write
    /// of the same device flag becomes NOPs.
    fn sites(self) -> [Site; 2] {
        match self {
            Arch::X64 => [
                (
                    &[0x39, 0xbe, 0x90, 0x01, 0, 0, 0x75, 0x46],
                    &[0x39, 0xbe, 0x90, 0x01, 0, 0, 0xeb, 0x46],
                ),
                (
                    &[0x44, 0x39, 0xa6, 0x90, 0x01, 0, 0, 0x75, 0x07, 0x44, 0x89, 0x86, 0x90, 0x01, 0, 0],
                    &[0x44, 0x39, 0xa6, 0x90, 0x01, 0, 0, 0x75, 0x07, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90],
                ),
            ],
            Arch::X86 => [
                (
                    &[0x39, 0x9e, 0x08, 0x01, 0, 0, 0x75, 0x47],
                    &[0x39, 0x9e, 0x08, 0x01, 0, 0, 0xeb, 0x47],
                ),
                (
                    &[0x83, 0xbb, 0x08, 0x01, 0, 0, 0, 0x75, 0x06, 0x89, 0xb3, 0x08, 0x01, 0, 0],
                    &[0x83, 0xbb, 0x08, 0x01, 0, 0, 0, 0x75, 0x06, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90],
                ),
            ],
        }
    }

    fn system_dll(self) -> PathBuf {
        match self {
            Arch::X64 => system::system_path("dsound.dll"),
            Arch::X86 => system::system_path("..\\SysWOW64\\dsound.dll"),
        }
    }
}

fn state_of(data: &[u8], arch: Arch) -> State {
    let count = |pattern| find(data, pattern).len();
    let sites = arch.sites();
    if sites.iter().all(|&(original, patched)| count(original) == 1 && count(patched) == 0) {
        State::Original
    } else if sites.iter().all(|&(original, patched)| count(original) == 0 && count(patched) == 1) {
        State::Patched
    } else {
        State::Unsupported
    }
}

fn apply(data: &[u8], arch: Arch, enable: bool) -> Option<Vec<u8>> {
    let expected = if enable { State::Original } else { State::Patched };
    if state_of(data, arch) != expected {
        return None;
    }
    let mut out = data.to_vec();
    for (original, patched) in arch.sites() {
        let (from, to) = if enable { (original, patched) } else { (patched, original) };
        let at = find(data, from)[0];
        out[at..at + to.len()].copy_from_slice(to);
    }
    Some(out)
}

fn system_files() -> [(Arch, PathBuf); 2] {
    [(Arch::X64, Arch::X64.system_dll()), (Arch::X86, Arch::X86.system_dll())]
}

/// The state shared by the 64-bit and 32-bit files; a mix of the two is `Unsupported`.
fn combined(files: &[(Arch, PathBuf)]) -> State {
    let mut states = files
        .iter()
        .map(|(arch, path)| std::fs::read(path).map_or(State::Unsupported, |data| state_of(&data, *arch)));
    let first = states.next().unwrap_or_default();
    if states.all(|s| s == first) { first } else { State::Unsupported }
}

pub fn state() -> State {
    combined(&system_files())
}

/// Switches all files, or none of them.
fn switch(files: &[(Arch, PathBuf)], enable: bool) -> Result<(), String> {
    let mut changes = Vec::new();
    for (arch, path) in files {
        let current = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let next = apply(&current, *arch, enable)
            .ok_or_else(|| format!("{} is not in the expected state; nothing was changed", path.display()))?;
        changes.push((path, current, next));
    }
    for (done, (path, _, next)) in changes.iter().enumerate() {
        if let Err(error) = system::replace(path, next, enable) {
            for (path, previous, _) in &changes[..done] {
                let _ = system::replace(path, previous, !enable);
            }
            return Err(format!("Cannot replace {}: {error}", path.display()));
        }
    }
    for (path, ..) in &changes {
        system::remove_leftovers(path);
    }
    Ok(())
}

/// The elevated half of the request made by the window.
pub fn run(enable: bool) -> Result<(), String> {
    switch(&system_files(), enable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(arch: Arch) -> Vec<u8> {
        arch.sites().iter().flat_map(|(original, _)| original.iter().copied().chain([0xcc])).collect()
    }

    #[test]
    fn apply_round_trips() {
        for arch in [Arch::X86, Arch::X64] {
            let original = image(arch);
            let patched = apply(&original, arch, true).unwrap();
            assert_eq!(state_of(&patched, arch), State::Patched);
            assert!(apply(&patched, arch, true).is_none());
            assert_eq!(apply(&patched, arch, false).unwrap(), original);
        }
        assert_eq!(state_of(b"some other dll", Arch::X64), State::Unsupported);
    }
}
