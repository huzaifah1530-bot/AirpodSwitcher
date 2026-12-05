//! Keeps Hop at a stable path. Opening the exe straight from a downloaded zip
//! runs it from a Temp folder that Windows cleans up, which breaks "Start with
//! Windows" and the firewall rule. In that case Hop copies itself to
//! `%LOCALAPPDATA%\Programs\Hop` and relaunches from there.
//!
//! Also handles upgrades: launching a new copy closes the running one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
use windows::core::w;

pub const WINDOW_CLASS: windows::core::PCWSTR = w!("HopTrayWindow");

pub fn install_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Programs").join("Hop")
}

fn is_under(path: &Path, dir: &Path) -> bool {
    let (Ok(p), Ok(d)) = (path.canonicalize(), dir.canonicalize()) else { return false };
    p.starts_with(d)
}

/// True when running from somewhere Windows may delete (Temp, zip preview).
pub fn running_from_temp() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    is_under(&exe, &std::env::temp_dir())
}

/// Takes the single-instance lock, closing an already-running Hop (for
/// example an older version) if there is one. Returns `None` if the other
/// instance wouldn't quit.
pub fn take_instance_lock() -> Option<HANDLE> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut asked = false;
    loop {
        let handle = unsafe { CreateMutexW(None, true, w!("Local\\HopListener")) }.ok()?;
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Some(handle);
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        if !asked {
            if let Ok(window) = unsafe { FindWindowW(WINDOW_CLASS, None) } {
                unsafe {
                    let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            asked = true;
        }
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Copies this exe into the install folder and starts it. The caller should
/// exit right after. Any running Hop must already be closed (the file may be in use).
pub fn install_and_relaunch() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join("hop-listener.exe");
    std::fs::copy(&exe, &target).map_err(|e| format!("Couldn't copy Hop to {}: {e}", dir.display()))?;
    std::process::Command::new(&target).spawn().map_err(|e| e.to_string())?;
    crate::log!("install: copied to {} and relaunched", target.display());
    Ok(())
}
