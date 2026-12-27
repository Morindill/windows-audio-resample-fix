# WinARF — Windows Audio Resample Fix

A small Windows app that does two things:

- makes Windows convert sample rates with a better filter, and
- holds your audio devices at a chosen shared-mode buffer size.

> **Warning**
> The resampling patches modify files in `System32`, which breaks their digital signature.
> Anti-cheat software in online games may reject them. Use at your own risk.
> Know how to [recover by hand](#recovery) before you enable a patch.

This project is not affiliated with Microsoft. Modifying Windows system files may not be allowed by the Windows licence terms.
It contains no Microsoft binaries: files are patched on your own machine.

**Contents:** [Resampling](#resampling) · [Device Buffer](#device-buffer) · [Compatibility](#compatibility) ·
[Measurements](#measurements) · [Build](#build) · [Antivirus warnings](#antivirus-warnings) ·
[Recovery](#recovery) · [License](#license)

## Resampling

Each patch can be enabled and restored separately. Enabling or restoring needs administrator rights.

| Patch | File | What changes | After switching |
|---|---|---|---|
| Windows audio engine | `audiodg.exe` | Always uses the highest quality filter (Kaiser sinc, half length 30) | The audio service restarts; apps playing sound may need a restart |
| DirectSound | `dsound.dll` (64-bit and 32-bit) | No drop to the low quality filter after 3 sounds or a pitch change. Uses more CPU | Restart running programs |
| XAudio2 | `XAudio2_9.dll` (64-bit), adds `xasrc.dll` | 60-tap Kaiser sinc instead of linear interpolation. Adds 30 samples of delay and uses more CPU | Restart running programs |

- The original file is kept next to the patched one as `.orig`. **Restore original** puts it back.
- A file is only patched if the expected bytes are found. Otherwise the button is disabled and nothing is changed.
- Windows updates and `sfc /scannow` can put the original files back. Enable the patch again afterwards.
- The audio engine patch may require `DisableProtectedAudioDG` = `1` (DWORD) under
  `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Audio`. This turns off the protected audio path,
  which some DRM content relies on. If the patched engine produces no stream, the app rolls it back.

## Device Buffer

Locks every output device (and optionally recording devices) to a chosen period, for example 128, 256 or 480 frames.
The supported range depends on the device driver. The lock lasts while the app is running, including in the tray.

## Compatibility

Developed on Windows 11 (build 26300), with these versions of the original files:

| File | Version |
|---|---|
| `System32\audiodg.exe` | 10.0.26100.10248 |
| `System32\dsound.dll` | 10.0.26100.9818 |
| `SysWOW64\dsound.dll` | 10.0.26100.9818 |
| `System32\XAudio2_9.dll` | 10.0.26100.9818 |

The patches look for specific bytes. Other versions may be shown as unsupported, in which case nothing is changed.
To see your version:

```powershell
(Get-Item $env:windir\System32\audiodg.exe).VersionInfo.FileVersionRaw
```

## Measurements

[`evaluation/`](evaluation) holds REW screenshots with each patch on and off: a 44.1 kHz sine at -6 dBFS,
converted to 48 kHz and recorded through Voicemeeter. The `48000` files are the baseline without conversion.
Compare **THD+N**: most resampling artefacts are not harmonics, so THD alone misses them.

XAudio2, 10 kHz — off / on:

![XAudio2 10 kHz, patch off](evaluation/xaudio2_44100_10000Hz_off.png)
![XAudio2 10 kHz, patch on](evaluation/xaudio2_44100_10000Hz_on.png)

Audio engine (WASAPI shared), 1 kHz — off / on:

![WASAPI 1 kHz, patch off](evaluation/wasapi_44100_1000Hz_off.png)
![WASAPI 1 kHz, patch on](evaluation/wasapi_44100_1000Hz_on.png)

## Build

Requires the Rust stable MSVC toolchain (`x86_64-pc-windows-msvc`) and the Visual Studio C++ build tools.

```powershell
cargo build --release
```

The result is `target\release\winarf.exe`. It carries `xasrc.dll` inside, so the exe is all you need.

```powershell
cargo test --workspace
```

## Settings

Autostart, start in tray, close to tray and theme are on the settings page (gear icon).
Settings are saved in `%APPDATA%\winarf.ini`. Autostart stores the path of the exe, so turn it on again if you move it.

## Antivirus warnings

The exe is not signed, and it changes system files, takes ownership of them and restarts the audio service.
Microsoft Defender might flag it as a virus.

## Recovery

Use this if there is no sound, or a program stops working, and **Restore original** is not available.

First try the Windows file checker in an administrator PowerShell, then restart the computer:

```powershell
sfc /scannow
```

If that does not help, put the `.orig` copy back by hand. Set `$f` to the affected file:

```powershell
$f = "$env:windir\System32\audiodg.exe"   # or System32\dsound.dll, SysWOW64\dsound.dll, System32\XAudio2_9.dll
if (Test-Path "$f.orig") {
    Stop-Service Audiosrv -Force
    takeown /f $f /a
    icacls $f /grant "*S-1-5-32-544:F"
    Rename-Item $f "$(Split-Path $f -Leaf).broken"
    Copy-Item "$f.orig" $f
    Start-Service Audiosrv
}
```

Restart the computer afterwards. The `.broken` file can then be deleted.

## Uninstall

1. Use **Restore original** on every enabled patch.
2. Turn off **Start with Windows** and quit from the tray menu.
3. Delete `winarf.exe` and `%APPDATA%\winarf.ini`.

## Source layout

| Path | Contents |
|---|---|
| `src/patch/` | The three system file patches |
| `src/audio.rs` | Device listing and period locking |
| `src/system.rs`, `src/service.rs` | Elevation, file permissions and audio service control |
| `src/ui/` | The window (egui) |
| `xasrc/` | The sinc resampler DLL used by the XAudio2 patch |

## License

[MIT](LICENSE) © 2026 Hangxuan Hu
