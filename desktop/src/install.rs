//! Where Hop runs from, and making sure only one copy runs.
//!
//! * **Installed**: `%LOCALAPPDATA%\Programs\Hop\Hop.exe`, put there by the
//!   installer. Data lives in `%APPDATA%\Hop`.
//! * **Portable**: any copy named `HopPortable.exe`. Data lives in a
//!   `HopData` folder next to it, and it doesn't start with Windows unless asked.
//! * **Loose**: any other copy. If it's running from a Temp folder (opened
//!   straight from a zip), it installs itself and relaunches from there.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_APP, WM_CLOSE};
use windows::core::w;

/// Class of the hidden tray window; other copies find a running Hop by it.
pub const WINDOW_CLASS: windows::core::PCWSTR = w!("HopTrayWindow");
/// Posted to a running Hop to bring its window to the front.
pub const WM_SHOW_WINDOW: u32 = WM_APP + 10;
const MUTEX_NAME: windows::core::PCWSTR = w!("Local\\HopListener");
pub const EXE_NAME: &str = "Hop.exe";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Installed,
    Portable,
    Loose,
}

pub fn install_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Programs").join("Hop")
}

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

pub fn mode() -> Mode {
    let Some(exe) = exe() else { return Mode::Loose };
    let stem = exe.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if stem.starts_with("hopportable") {
        return Mode::Portable;
    }
    if exe.parent().is_some_and(|dir| same_dir(dir, &install_dir())) {
        return Mode::Installed;
    }
    Mode::Loose
}

/// Folder that holds config, keys and the log.
pub fn data_dir() -> PathBuf {
    if mode() == Mode::Portable
        && let Some(dir) = exe().and_then(|e| e.parent().map(Path::to_path_buf))
    {
        return dir.join("HopData");
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Hop")
}

/// True when running from somewhere Windows may delete (Temp, zip preview).
pub fn running_from_temp() -> bool {
    let (Some(exe), Ok(temp)) = (exe(), std::env::temp_dir().canonicalize()) else { return false };
    exe.canonicalize().is_ok_and(|e| e.starts_with(temp))
}

fn running_window() -> Option<HWND> {
    unsafe { FindWindowW(WINDOW_CLASS, None) }.ok().filter(|h| !h.is_invalid())
}

fn window_exe(window: HWND) -> Option<PathBuf> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    crate::util::process_path(pid).map(PathBuf::from)
}

pub enum Instance {
    /// This process owns the lock; keep the handle alive for the process lifetime.
    Primary(HANDLE),
    /// The same copy of Hop was already running; it was asked to show its window.
    AlreadyRunning,
    /// Another copy wouldn't quit.
    Busy,
}

/// Takes the single-instance lock. Launching the same Hop again just shows
/// the running one's window; launching a different copy (an upgrade, or
/// portable vs installed) closes the old one and takes over.
pub fn acquire() -> Instance {
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut asked = false;
    loop {
        let Ok(handle) = (unsafe { CreateMutexW(None, true, MUTEX_NAME) }) else { return Instance::Busy };
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Instance::Primary(handle);
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        if !asked && let Some(window) = running_window() {
            let same = match (window_exe(window), exe()) {
                (Some(theirs), Some(ours)) => theirs.to_string_lossy().eq_ignore_ascii_case(&ours.to_string_lossy()),
                _ => false,
            };
            unsafe {
                if same {
                    let _ = PostMessageW(Some(window), WM_SHOW_WINDOW, WPARAM(0), LPARAM(0));
                    return Instance::AlreadyRunning;
                }
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            asked = true;
        }
        if Instant::now() > deadline {
            return Instance::Busy;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// `Hop.exe --quit`: closes a running Hop and waits for it to exit. Used by
/// the installer and uninstaller.
pub fn quit_running() -> bool {
    let Some(window) = running_window() else { return true };
    unsafe {
        let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if running_window().is_none() {
            // Give the process a moment to release its files after the window goes.
            std::thread::sleep(Duration::from_millis(300));
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Copies this exe into the install folder as Hop.exe and starts it. The
/// caller should exit right after.
pub fn install_and_relaunch() -> Result<(), String> {
    let exe = exe().ok_or("Can't find Hop's own path.")?;
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(EXE_NAME);
    std::fs::copy(&exe, &target).map_err(|e| format!("Couldn't copy Hop to {}: {e}", dir.display()))?;
    std::process::Command::new(&target).spawn().map_err(|e| e.to_string())?;
    crate::log!("install: copied to {} and relaunched", target.display());
    Ok(())
}

/// Removes the `hop-listener.exe` that versions before 1.1 installed.
pub fn remove_legacy_files() {
    let old = install_dir().join("hop-listener.exe");
    if old.exists() && exe().is_some_and(|e| e != old) {
        match std::fs::remove_file(&old) {
            Ok(()) => crate::log!("install: removed legacy {}", old.display()),
            Err(e) => crate::log!("install: couldn't remove {}: {e}", old.display()),
        }
    }
}
