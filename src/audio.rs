use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::core::{Result, HSTRING};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

#[derive(Clone, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub capture: bool,
    pub default: u32,
    pub step: u32,
    pub min: u32,
    pub max: u32,
    pub current: u32,
    pub rate: u32,
}

impl Device {
    /// The supported period closest to `target`.
    pub fn period_for(&self, target: u32) -> u32 {
        let step = self.step.max(1);
        ((target + step / 2) / step * step).clamp(self.min, self.max)
    }
}

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub fn list() -> Result<Vec<Device>> {
    let mut devices = Vec::new();
    unsafe {
        let enumerator = enumerator()?;
        for (flow, capture) in [(eRender, false), (eCapture, true)] {
            let collection = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for i in 0..collection.GetCount()? {
                let device = collection.Item(i)?;
                if let Ok(info) = describe(&device, capture) {
                    devices.push(info);
                }
            }
        }
    }
    Ok(devices)
}

unsafe fn describe(device: &IMMDevice, capture: bool) -> Result<Device> {
    unsafe {
        let raw_id = device.GetId()?;
        let id = raw_id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw_id.0 as *const _));
        let name = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?
            .to_string();
        let mut info = Device { id, name, capture, ..Default::default() };

        let client: IAudioClient3 = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        info.rate = (*format).nSamplesPerSec;
        let range = client.GetSharedModeEnginePeriod(
            format,
            &mut info.default,
            &mut info.step,
            &mut info.min,
            &mut info.max,
        );
        CoTaskMemFree(Some(format as *const _));
        range?;

        let mut current_format = std::ptr::null_mut();
        client.GetCurrentSharedModeEnginePeriod(&mut current_format, &mut info.current)?;
        CoTaskMemFree(Some(current_format as *const _));
        Ok(info)
    }
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Status {
    Starting,
    Locked,
    /// Another program holds a different period.
    Busy,
    Failed(i32),
}

/// A thread holding a silent stream that keeps one device at the requested period.
pub struct Lock {
    pub id: String,
    pub frames: u32,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Lock {
    pub fn start(device: &Device, frames: u32) -> Lock {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::Starting));
        let (id, capture) = (device.id.clone(), device.capture);
        let (thread_id, thread_stop, thread_status) = (id.clone(), stop.clone(), status.clone());
        let thread = thread::spawn(move || {
            init_com();
            // Reopens the stream after a device change or an audio service restart.
            while !thread_stop.load(Ordering::Relaxed) {
                if let Err(e) = hold(&thread_id, capture, frames, &thread_stop, &thread_status) {
                    *thread_status.lock().unwrap() = if e.code() == AUDCLNT_E_ENGINE_PERIODICITY_LOCKED {
                        Status::Busy
                    } else {
                        Status::Failed(e.code().0)
                    };
                    thread::sleep(Duration::from_secs(1));
                }
            }
        });
        Lock { id, frames, status, stop, thread: Some(thread) }
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap()
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn hold(id: &str, capture: bool, frames: u32, stop: &AtomicBool, status: &Mutex<Status>) -> Result<()> {
    unsafe {
        let device = enumerator()?.GetDevice(&HSTRING::from(id))?;
        let client: IAudioClient3 = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let init = client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, frames, format, None);
        CoTaskMemFree(Some(format as *const _));
        init?;
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let size = client.GetBufferSize()?;
        let silent = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;

        if capture {
            let reader: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            *status.lock().unwrap() = Status::Locked;
            while !stop.load(Ordering::Relaxed) {
                WaitForSingleObject(event.0, 200);
                while reader.GetNextPacketSize()? > 0 {
                    let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                    reader.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                    reader.ReleaseBuffer(count)?;
                }
            }
        } else {
            let writer: IAudioRenderClient = client.GetService()?;
            writer.GetBuffer(size)?;
            writer.ReleaseBuffer(size, silent)?;
            client.Start()?;
            *status.lock().unwrap() = Status::Locked;
            while !stop.load(Ordering::Relaxed) {
                WaitForSingleObject(event.0, 200);
                let free = size - client.GetCurrentPadding()?;
                if free > 0 {
                    writer.GetBuffer(free)?;
                    writer.ReleaseBuffer(free, silent)?;
                }
            }
        }
        client.Stop()
    }
}

/// Succeeds if the audio engine runs a stream on the default output device.
pub fn probe() -> Result<()> {
    unsafe {
        let device = enumerator()?.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, 0, format, None);
        CoTaskMemFree(Some(format as *const _));
        init?;
        let event = Event(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let writer: IAudioRenderClient = client.GetService()?;
        let size = client.GetBufferSize()?;
        let silent = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
        writer.GetBuffer(size)?;
        writer.ReleaseBuffer(size, silent)?;
        client.Start()?;
        for _ in 0..100 {
            if WaitForSingleObject(event.0, 1000) != WAIT_OBJECT_0 {
                return Err(AUDCLNT_E_SERVICE_NOT_RUNNING.into());
            }
            let free = size - client.GetCurrentPadding()?;
            writer.GetBuffer(free)?;
            writer.ReleaseBuffer(free, silent)?;
        }
        client.Stop()
    }
}
