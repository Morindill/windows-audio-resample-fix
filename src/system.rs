//! Elevation and replacement of system files.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub fn system_path(relative: &str) -> PathBuf {
    let windir = std::env::var_os("windir").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(windir).join("System32").join(relative)
}

/// Runs this program elevated with the given arguments; true if it succeeded.
pub fn elevate(arguments: &str) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = HSTRING::from(exe.as_os_str());
    let args = HSTRING::from(arguments);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| "Administrator permission was not granted".to_string())?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let got = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        got.map_err(|e| e.to_string())?;
        Ok(code == 0)
    }
}

fn run_hidden(program: &str, args: &[&str]) {
    let _ = Command::new(system_path(program))
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output();
}

pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Restores the permissions of an untouched system file.
fn lock_down(path: &Path) {
    let path = path.to_string_lossy();
    run_hidden("icacls.exe", &[&path, "/grant:r", "*S-1-5-32-544:(RX)"]);
    run_hidden("icacls.exe", &[&path, "/setowner", "NT SERVICE\\TrustedInstaller"]);
}

/// Deletes files set aside earlier; ones still loaded by a program stay until next time.
pub fn remove_leftovers(target: &Path) {
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else { return };
    let prefix = format!("{}.old", name.to_string_lossy());
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Puts `content` at `target`. A loaded DLL cannot be overwritten but can be renamed,
/// so the current file is moved aside first. The untouched file is kept as `.orig`.
pub fn replace(target: &Path, content: &[u8], enable: bool) -> std::io::Result<()> {
    let text = target.to_string_lossy();
    run_hidden("takeown.exe", &["/f", &text, "/a"]);
    run_hidden("icacls.exe", &[&text, "/grant", "*S-1-5-32-544:F"]);

    let backup = with_suffix(target, ".orig");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let aside = with_suffix(target, &format!(".old{stamp}"));
    let restore_backup = !enable && std::fs::read(&backup).is_ok_and(|data| data == content);
    let staged = with_suffix(target, ".new");
    if !restore_backup {
        std::fs::write(&staged, content)?;
    }

    std::fs::rename(target, &aside)?;
    let source = if restore_backup { &backup } else { &staged };
    if let Err(error) = std::fs::rename(source, target) {
        std::fs::rename(&aside, target)?;
        return Err(error);
    }
    if enable {
        // A backup from before a Windows update is replaced by the current original.
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(&aside, &backup)?;
    } else {
        let _ = std::fs::remove_file(&backup);
        lock_down(target);
    }
    Ok(())
}
