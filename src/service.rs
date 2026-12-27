//! Stops and starts the Windows audio service.

use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SERVICE_ALREADY_RUNNING, ERROR_TIMEOUT, WAIT_OBJECT_0};
use windows::Win32::Security::SE_DEBUG_NAME;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

use crate::system;

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

impl Handle {
    fn open(manager: &Handle, name: PCWSTR) -> Result<Handle> {
        let access = SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS;
        unsafe { OpenServiceW(manager.0, name, access).map(Handle) }
    }

    fn wait_for(&self, state: SERVICE_STATUS_CURRENT_STATE) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let mut status = SERVICE_STATUS::default();
            unsafe { QueryServiceStatus(self.0, &mut status)? };
            if status.dwCurrentState == state {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(ERROR_TIMEOUT.into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn stop(&self) -> Result<()> {
        let mut status = SERVICE_STATUS::default();
        unsafe {
            QueryServiceStatus(self.0, &mut status)?;
            if status.dwCurrentState != SERVICE_STOPPED {
                ControlService(self.0, SERVICE_CONTROL_STOP, &mut status)?;
            }
        }
        self.wait_for(SERVICE_STOPPED)
    }

    fn start(&self) -> Result<()> {
        if let Err(error) = unsafe { StartServiceW(self.0, None) } {
            if error.code() != ERROR_SERVICE_ALREADY_RUNNING.to_hresult() {
                return Err(error);
            }
        }
        self.wait_for(SERVICE_RUNNING)
    }
}

/// The audio service and the services that were running on top of it.
pub struct Audio {
    service: Handle,
    /// In the order they have to be stopped.
    dependents: Vec<Handle>,
}

impl Audio {
    pub fn open() -> Result<Audio> {
        let manager = unsafe { Handle(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?) };
        let service = Handle::open(&manager, w!("Audiosrv"))?;
        // 64 KB is the most this call returns; u64 elements keep the entries aligned.
        let mut buffer = vec![0u64; 8192];
        let (mut needed, mut count) = (0, 0);
        let entries = buffer.as_mut_ptr().cast::<ENUM_SERVICE_STATUSW>();
        let dependents = unsafe {
            EnumDependentServicesW(service.0, SERVICE_ACTIVE, Some(entries), 65536, &mut needed, &mut count)?;
            std::slice::from_raw_parts(entries, count as usize)
                .iter()
                .map(|entry| Handle::open(&manager, PCWSTR(entry.lpServiceName.0)))
                .collect::<Result<Vec<_>>>()?
        };
        Ok(Audio { service, dependents })
    }

    /// Stops the services and makes sure the engine process is gone.
    pub fn stop(&self) -> Result<()> {
        for dependent in &self.dependents {
            dependent.stop()?;
        }
        self.service.stop()?;
        end_engine()
    }

    pub fn start(&self) -> Result<()> {
        self.service.start()?;
        for dependent in self.dependents.iter().rev() {
            dependent.start()?;
        }
        Ok(())
    }
}

fn engine_processes() -> Result<Vec<u32>> {
    let mut found = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            let length = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&entry.szExeFile[..length]).eq_ignore_ascii_case("audiodg.exe") {
                found.push(entry.th32ProcessID);
            }
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(found)
}

/// Gives audiodg.exe two seconds to exit by itself, then ends it.
fn end_engine() -> Result<()> {
    let processes = engine_processes()?;
    if processes.is_empty() {
        return Ok(());
    }
    // The engine runs under a service account.
    system::enable_privilege(SE_DEBUG_NAME)?;
    for id in processes {
        unsafe {
            // Fails when the process has exited in the meantime.
            let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) else { continue };
            if WaitForSingleObject(process, 2000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(process, 1);
                WaitForSingleObject(process, 5000);
            }
            let _ = CloseHandle(process);
        }
    }
    Ok(())
}
