//! Elevation and replacement of system files.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, ERROR_NOT_ALL_ASSIGNED, HANDLE, HLOCAL, LUID};
use windows::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, ACCESS_MODE,
    EXPLICIT_ACCESS_W, GRANT_ACCESS, SET_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_GROUP, TRUSTEE_IS_SID, TRUSTEE_W,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetSecurityDescriptorControl, LookupPrivilegeValueW, ACL, DACL_SECURITY_INFORMATION,
    LUID_AND_ATTRIBUTES, NO_INHERITANCE, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, SE_PRIVILEGE_ENABLED, SE_RESTORE_NAME,
    SE_TAKE_OWNERSHIP_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::{FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
};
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

pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

const ADMINISTRATORS: PCWSTR = w!("S-1-5-32-544");
const TRUSTED_INSTALLER: PCWSTR = w!("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464");

/// Turns on a privilege that the elevated token holds in a disabled state.
pub fn enable_privilege(name: PCWSTR) -> windows::core::Result<()> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let mut luid = LUID::default();
        let result = LookupPrivilegeValueW(None, name, &mut luid).and_then(|()| {
            let privileges = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
            };
            AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None)?;
            // Success is reported even when the token does not hold the privilege.
            match GetLastError() {
                ERROR_NOT_ALL_ASSIGNED => Err(ERROR_NOT_ALL_ASSIGNED.into()),
                _ => Ok(()),
            }
        });
        let _ = CloseHandle(token);
        result
    }
}

/// A SID parsed from its string form, freed on drop.
struct Sid(PSID);

impl Sid {
    fn new(text: PCWSTR) -> windows::core::Result<Sid> {
        let mut sid = PSID::default();
        unsafe { ConvertStringSidToSidW(text, &mut sid)? };
        Ok(Sid(sid))
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

fn set_owner(path: &Path, owner: PCWSTR) -> windows::core::Result<()> {
    let name = HSTRING::from(path.as_os_str());
    let sid = Sid::new(owner)?;
    unsafe {
        SetNamedSecurityInfoW(&name, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(sid.0), None, None, None).ok()
    }
}

/// Adds to (`GRANT_ACCESS`) or replaces (`SET_ACCESS`) what Administrators may do with a file.
fn set_admin_access(path: &Path, mode: ACCESS_MODE, rights: u32) -> windows::core::Result<()> {
    let name = HSTRING::from(path.as_os_str());
    let sid = Sid::new(ADMINISTRATORS)?;
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: mode,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_GROUP,
            ptstrName: PWSTR(sid.0 .0.cast()),
            ..Default::default()
        },
    };
    unsafe {
        let mut old: *mut ACL = std::ptr::null_mut();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        GetNamedSecurityInfoW(
            &name,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut old),
            None,
            &mut descriptor,
        )
        .ok()?;
        let mut new: *mut ACL = std::ptr::null_mut();
        let result = SetEntriesInAclW(Some(&[entry]), Some(old), &mut new).ok().and_then(|()| {
            let (mut control, mut revision) = (0u16, 0u32);
            GetSecurityDescriptorControl(descriptor, &mut control, &mut revision)?;
            // A list that does not inherit from its folder has to stay that way.
            let mut what = DACL_SECURITY_INFORMATION;
            if control & SE_DACL_PROTECTED.0 != 0 {
                what |= PROTECTED_DACL_SECURITY_INFORMATION;
            }
            SetNamedSecurityInfoW(&name, SE_FILE_OBJECT, what, None, None, Some(new), None).ok()
        });
        LocalFree(Some(HLOCAL(new.cast())));
        LocalFree(Some(HLOCAL(descriptor.0)));
        result
    }
}

/// Lets an elevated process rename and replace a file owned by Windows.
pub fn take_ownership(path: &Path) -> windows::core::Result<()> {
    enable_privilege(SE_TAKE_OWNERSHIP_NAME)?;
    set_owner(path, ADMINISTRATORS)?;
    set_admin_access(path, GRANT_ACCESS, FILE_ALL_ACCESS.0)
}

/// Restores the permissions of an untouched system file.
pub fn lock_down(path: &Path) -> windows::core::Result<()> {
    // Naming another account as owner needs this privilege.
    enable_privilege(SE_RESTORE_NAME)?;
    set_admin_access(path, SET_ACCESS, (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0)?;
    set_owner(path, TRUSTED_INSTALLER)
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
    take_ownership(target)?;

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
        // The file is already restored; failing to tighten its permissions does not undo that.
        let _ = lock_down(target);
    }
    Ok(())
}
