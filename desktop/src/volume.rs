//! PC volume: the default output's master level, and per-app levels (the
//! same sessions Windows' Volume Mixer shows).

use std::collections::BTreeMap;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
    MMDeviceEnumerator, eMultimedia, eRender,
};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::core::{Interface, PCWSTR, PWSTR};

use crate::link::proto::MixerApp;
use crate::util::{take_pwstr, wide};

const SYSTEM_ID: &str = "system";

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn endpoint_volume() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None) }
}

/// Default output's volume, 0.0–1.0. Needs COM on this thread.
pub fn master() -> Option<f32> {
    unsafe { endpoint_volume().ok()?.GetMasterVolumeLevelScalar().ok() }
}

pub fn set_master(level: f32) -> Result<(), String> {
    let level = level.clamp(0.0, 1.0);
    unsafe { endpoint_volume().and_then(|v| v.SetMasterVolumeLevelScalar(level, std::ptr::null())) }.map_err(|e| e.message())
}

struct Session {
    key: String,
    name: String,
    volume: ISimpleAudioVolume,
}

/// Every live audio session on the default output, keyed by process.
fn sessions() -> windows::core::Result<Vec<Session>> {
    let device = unsafe { enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia)? };
    let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let list = unsafe { manager.GetSessionEnumerator()? };
    let mut out = Vec::new();
    for i in 0..unsafe { list.GetCount()? } {
        let Ok(control) = (unsafe { list.GetSession(i) }) else { continue };
        if unsafe { control.GetState() }.ok() == Some(AudioSessionStateExpired) {
            continue;
        }
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else { continue };
        let Ok(volume) = control.cast::<ISimpleAudioVolume>() else { continue };
        if unsafe { control2.IsSystemSoundsSession() } == S_OK {
            out.push(Session { key: SYSTEM_ID.into(), name: "System Sounds".into(), volume });
            continue;
        }
        let Ok(pid) = (unsafe { control2.GetProcessId() }) else { continue };
        let display = unsafe { control.GetDisplayName() }.map(take_pwstr).unwrap_or_default();
        let name = if !display.is_empty() && !display.starts_with('@') { display } else { process_name(pid) };
        out.push(Session { key: pid.to_string(), name, volume });
    }
    Ok(out)
}

/// Apps with audio sessions, loudest-named first, as the phone's mixer shows them.
pub fn apps() -> Vec<MixerApp> {
    let mut grouped: BTreeMap<String, MixerApp> = BTreeMap::new();
    for s in sessions().unwrap_or_default() {
        grouped.entry(s.key.clone()).or_insert_with(|| MixerApp {
            id: s.key.clone(),
            name: s.name.clone(),
            level: unsafe { s.volume.GetMasterVolume() }.unwrap_or(1.0),
            muted: unsafe { s.volume.GetMute() }.map(|b| b.as_bool()).unwrap_or(false),
        });
    }
    let mut apps: Vec<MixerApp> = grouped.into_values().collect();
    // System Sounds last, everything else alphabetical.
    apps.sort_by_key(|a| (a.id == SYSTEM_ID, a.name.to_lowercase()));
    apps
}

/// Applies to every session the app owns (browsers often have several).
pub fn set_app(id: &str, level: Option<f32>, muted: Option<bool>) -> Result<(), String> {
    let mut found = false;
    for s in sessions().map_err(|e| e.message())?.into_iter().filter(|s| s.key == id) {
        found = true;
        unsafe {
            if let Some(level) = level {
                s.volume.SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null()).map_err(|e| e.message())?;
            }
            if let Some(muted) = muted {
                s.volume.SetMute(muted, std::ptr::null()).map_err(|e| e.message())?;
            }
        }
    }
    if found { Ok(()) } else { Err("That app isn't playing anymore.".into()) }
}

/// "Google Chrome" from chrome.exe's version info, or "Chrome" from its file name.
fn process_name(pid: u32) -> String {
    let Some(path) = process_path(pid) else { return format!("App {pid}") };
    file_description(&path).unwrap_or_else(|| {
        let stem = Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut chars = stem.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or(stem)
    })
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn file_description(path: &str) -> Option<String> {
    let file = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, data.as_mut_ptr() as _).ok()?;

        // First language/code page pair from the translation table.
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let query = wide(r"\VarFileInfo\Translation");
        if !VerQueryValueW(data.as_ptr() as _, PCWSTR(query.as_ptr()), &mut ptr, &mut len).as_bool() || len < 4 {
            return None;
        }
        let pair = std::slice::from_raw_parts(ptr as *const u16, 2);
        let query = wide(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", pair[0], pair[1]));
        if !VerQueryValueW(data.as_ptr() as _, PCWSTR(query.as_ptr()), &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let text = std::slice::from_raw_parts(ptr as *const u16, len as usize);
        let s = String::from_utf16_lossy(text).trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}
