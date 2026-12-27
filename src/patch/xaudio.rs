//! Patches the 64-bit system XAudio2_9.dll to resample with the sinc filter in xasrc.dll
//! instead of linear interpolation.

use std::path::{Path, PathBuf};

use super::{find, State};
use crate::system;

/// Built from the `xasrc` crate by build.rs.
const RESAMPLER: &[u8] = include_bytes!(env!("XASRC_DLL"));

const CODE_SECTION: &[u8; 8] = b".xasrc\0\0";
const DATA_SECTION: &[u8; 8] = b".xasrcd\0";

/// `call [this+0x88]` in CAudioSRC::Process, up to the displacement of the call.
const CALL: &[u8] = &[0x48, 0x8b, 0x83, 0x88, 0, 0, 0, 0x48, 0x8d, 0x4b, 0x40, 0xe8];

/// (original, patched), all the same length.
const SITES: [(&[u8], &[u8]); 4] = [
    // Process: take the resampling path at a ratio of 1.0 too.
    (
        &[0x0f, 0x8a, 0xd0, 0, 0, 0, 0x0f, 0x85, 0xca, 0, 0, 0],
        &[0xe9, 0xd1, 0, 0, 0, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90],
    ),
    // LockForProcess: 256 bytes of history per channel (imul edx, r13d, 256).
    (
        &[0x42, 0x8d, 0x14, 0x6d, 0, 0, 0, 0, 0x41, 0x03, 0xd5, 0x48, 0xc1, 0xe2, 0x02],
        &[0x41, 0x69, 0xd5, 0, 1, 0, 0, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90],
    ),
    // LockForProcess: clear all of it (imul r8d, r13d, 256).
    (
        &[
            0x46, 0x8d, 0x04, 0x6d, 0, 0, 0, 0, 0x0f, 0x57, 0xc9, 0x0f, 0x57, 0xc0, 0x45, 0x03, 0xc5, 0x33, 0xd2,
            0x49, 0xc1, 0xe0, 0x02,
        ],
        &[
            0x45, 0x69, 0xc5, 0, 1, 0, 0, 0x90, 0x0f, 0x57, 0xc9, 0x0f, 0x57, 0xc0, 0x90, 0x90, 0x90, 0x33, 0xd2,
            0x90, 0x90, 0x90, 0x90,
        ],
    ),
    // Reset: clear all of it (imul r8, rax, 256).
    (
        &[0x48, 0x8b, 0x43, 0x74, 0x33, 0xd2, 0x4c, 0x8d, 0x04, 0x40, 0x49, 0xc1, 0xe0, 0x02],
        &[0x48, 0x8b, 0x43, 0x74, 0x33, 0xd2, 0x4c, 0x69, 0xc0, 0, 1, 0, 0, 0x90],
    ),
];

fn get16(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize)
}

fn get32(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn put32(data: &mut [u8], at: usize, value: usize) {
    data[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

fn align(value: usize, to: usize) -> usize {
    value.div_ceil(to) * to
}

/// Offsets into a 64-bit PE image.
struct Pe {
    file_header: usize,
    optional: usize,
    table: usize,
    sections: usize,
}

impl Pe {
    fn parse(data: &[u8]) -> Option<Pe> {
        let signature = get32(data, 0x3c)?;
        if data.get(signature..signature + 4)? != b"PE\0\0" {
            return None;
        }
        let file_header = signature + 4;
        let optional = file_header + 20;
        if get16(data, optional)? != 0x20b {
            return None;
        }
        Some(Pe {
            file_header,
            optional,
            table: optional + get16(data, file_header + 16)?,
            sections: get16(data, file_header + 2)?,
        })
    }

    fn headers<'a>(&self, data: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
        data[self.table..self.table + self.sections * 40].chunks_exact(40)
    }

    /// (virtual address, size in the file, file offset)
    fn layout(header: &[u8]) -> (usize, usize, usize) {
        let field = |at| get32(header, at).unwrap_or(0);
        (field(12), field(16), field(20))
    }

    fn offset_of(&self, data: &[u8], rva: usize) -> Option<usize> {
        self.headers(data).map(Self::layout).find_map(|(va, size, raw)| (va..va + size).contains(&rva).then(|| rva - va + raw))
    }

    fn rva_of(&self, data: &[u8], offset: usize) -> Option<usize> {
        self.headers(data).map(Self::layout).find_map(|(va, size, raw)| (raw..raw + size).contains(&offset).then(|| offset - raw + va))
    }
}

fn state_of(data: &[u8]) -> State {
    let Some(pe) = Pe::parse(data) else { return State::Unsupported };
    if pe.headers(data).any(|h| h[..8] == *CODE_SECTION) {
        return State::Patched;
    }
    let unique = |pattern| find(data, pattern).len() == 1;
    if unique(CALL) && SITES.iter().all(|&(original, _)| unique(original)) {
        State::Original
    } else {
        State::Unsupported
    }
}

/// Appends a section; `content` must be placed at the address returned by `next_address`.
fn add_section(data: &mut Vec<u8>, name: &[u8; 8], content: &[u8], flags: u32) -> Option<()> {
    let pe = Pe::parse(data)?;
    let section_alignment = get32(data, pe.optional + 32)?;
    let file_alignment = get32(data, pe.optional + 36)?;
    let header = pe.table + pe.sections * 40;
    if header + 40 > get32(data, pe.optional + 60)? || data[header..header + 40].iter().any(|&b| b != 0) {
        return None;
    }
    let address = next_address(data)?;
    let raw = align(data.len(), file_alignment);
    let raw_size = align(content.len(), file_alignment);
    data.resize(raw, 0);
    data.extend_from_slice(content);
    data.resize(raw + raw_size, 0);

    data[header..header + 8].copy_from_slice(name);
    put32(data, header + 8, content.len());
    put32(data, header + 12, address);
    put32(data, header + 16, raw_size);
    put32(data, header + 20, raw);
    put32(data, header + 36, flags as usize);
    data[pe.file_header + 2..pe.file_header + 4].copy_from_slice(&(pe.sections as u16 + 1).to_le_bytes());
    put32(data, pe.optional + 56, align(address + content.len(), section_alignment));
    Some(())
}

fn next_address(data: &[u8]) -> Option<usize> {
    let pe = Pe::parse(data)?;
    let last = pe.headers(data).last()?;
    let end = get32(last, 12)? + get32(last, 8)?.max(get32(last, 16)?);
    Some(align(end, get32(data, pe.optional + 32)?))
}

/// The patched image: a new import of `xasrc_resample`, a stub that jumps to it,
/// and the call and history buffer sizes redirected.
fn apply(original: &[u8]) -> Option<Vec<u8>> {
    if state_of(original) != State::Original {
        return None;
    }
    let pe = Pe::parse(original)?;
    let directory = |index: usize| pe.optional + 112 + index * 8;
    let mut out = original.to_vec();

    // An embedded signature no longer matches and must stay at the end of the file.
    let signature = get32(&out, directory(4))?;
    if signature != 0 {
        out.truncate(signature);
        put32(&mut out, directory(4), 0);
        put32(&mut out, directory(4) + 4, 0);
    }
    put32(&mut out, directory(11), 0);
    put32(&mut out, directory(11) + 4, 0);

    let call = find(original, CALL)[0] + CALL.len() - 1;
    for (from, to) in SITES {
        let at = find(original, from)[0];
        out[at..at + to.len()].copy_from_slice(to);
    }

    let imports = pe.offset_of(original, get32(original, directory(1))?)?;
    let count = original[imports..].chunks_exact(20).position(|d| d.iter().all(|&b| b == 0))?;

    // The stub comes first, so its section is one page and the data follows it.
    let code_address = next_address(&out)?;
    let data_address = code_address + get32(&out, pe.optional + 32)?;

    let descriptors = (count + 2) * 20;
    let lookup = align(descriptors, 8);
    let thunks = lookup + 16;
    let dll_name = thunks + 16;
    let symbol = dll_name + 10;
    let mut table = original[imports..imports + count * 20].to_vec();
    table.resize(symbol, 0);
    put32(&mut table, count * 20, data_address + lookup);
    put32(&mut table, count * 20 + 12, data_address + dll_name);
    put32(&mut table, count * 20 + 16, data_address + thunks);
    put32(&mut table, lookup, data_address + symbol);
    put32(&mut table, thunks, data_address + symbol);
    table[dll_name..dll_name + 10].copy_from_slice(b"xasrc.dll\0");
    table.extend_from_slice(b"\0\0xasrc_resample\0");

    // jmp qword ptr [rip + thunk]
    let mut stub = vec![0xff, 0x25, 0, 0, 0, 0];
    put32(&mut stub, 2, data_address + thunks - (code_address + 6));

    add_section(&mut out, CODE_SECTION, &stub, 0x6000_0020)?;
    add_section(&mut out, DATA_SECTION, &table, 0xc000_0040)?;
    put32(&mut out, directory(1), data_address);
    put32(&mut out, directory(1) + 4, descriptors);
    put32(&mut out, pe.optional + 64, 0); // checksum

    let next_instruction = pe.rva_of(original, call)? + 5;
    put32(&mut out, call + 1, code_address - next_instruction);
    Some(out)
}

fn system_dll() -> PathBuf {
    system::system_path("XAudio2_9.dll")
}

fn resampler_path() -> PathBuf {
    system::system_path("xasrc.dll")
}

pub fn state() -> State {
    std::fs::read(system_dll()).map_or(State::Unsupported, |data| state_of(&data))
}

/// A resampler still loaded by a program cannot be overwritten, only renamed.
fn move_aside(path: &Path) {
    if path.exists() && std::fs::remove_file(path).is_err() {
        let aside = system::with_suffix(path, &format!(".old{}", std::process::id()));
        let _ = std::fs::rename(path, aside);
    }
}

fn enable() -> Result<(), String> {
    let target = system_dll();
    let current = std::fs::read(&target).map_err(|e| format!("Cannot read {}: {e}", target.display()))?;
    let next = apply(&current).ok_or("XAudio2_9.dll is not in the expected state; nothing was changed")?;
    let resampler = resampler_path();
    if !std::fs::read(&resampler).is_ok_and(|data| data == RESAMPLER) {
        move_aside(&resampler);
        std::fs::write(&resampler, RESAMPLER).map_err(|e| format!("Cannot write xasrc.dll: {e}"))?;
    }
    system::replace(&target, &next, true).map_err(|e| format!("Cannot replace XAudio2_9.dll: {e}"))
}

fn restore() -> Result<(), String> {
    let target = system_dll();
    if state() != State::Patched {
        return Err("XAudio2_9.dll is not patched; nothing was changed".into());
    }
    let backup = system::with_suffix(&target, ".orig");
    let original = std::fs::read(&backup).map_err(|e| format!("Cannot read the backup: {e}"))?;
    if state_of(&original) != State::Original {
        return Err("The backup is not an original XAudio2_9.dll; nothing was changed".into());
    }
    system::replace(&target, &original, false).map_err(|e| format!("Cannot restore XAudio2_9.dll: {e}"))?;
    move_aside(&resampler_path());
    Ok(())
}

/// The elevated half of the request made by the window.
pub fn run(on: bool) -> Result<(), String> {
    let result = if on { enable() } else { restore() };
    system::remove_leftovers(&system_dll());
    system::remove_leftovers(&resampler_path());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Patches a copy of this machine's DLL. With WARF_DUMP set, the result is written there.
    #[test]
    fn patches_the_system_dll() {
        let original = std::fs::read(system_dll()).unwrap();
        let original = match state_of(&original) {
            State::Patched => std::fs::read(system::with_suffix(&system_dll(), ".orig")).unwrap(),
            _ => original,
        };
        assert_eq!(state_of(&original), State::Original);
        let patched = apply(&original).unwrap();
        assert_eq!(state_of(&patched), State::Patched);
        assert!(apply(&patched).is_none());
        if let Ok(folder) = std::env::var("WARF_DUMP") {
            std::fs::write(Path::new(&folder).join("XAudio2_9.dll"), &patched).unwrap();
            std::fs::write(Path::new(&folder).join("xasrc.dll"), RESAMPLER).unwrap();
        }
    }

    #[test]
    fn other_files_are_unsupported() {
        assert_eq!(state_of(b"some other dll"), State::Unsupported);
    }
}
