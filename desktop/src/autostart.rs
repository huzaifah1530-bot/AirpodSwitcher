//! "Start with Windows" via the per-user Run key. No admin rights needed.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::core::w;

const RUN_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: windows::core::PCWSTR = w!("Hop");

fn command_line() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", exe.display()))
}

fn registered_value() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len))
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let chars = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars]))
}

/// True only if the Run entry points at this exact executable.
pub fn is_enabled() -> bool {
    registered_value().is_some_and(|v| Some(v) == command_line())
}

pub fn set_enabled(enabled: bool) {
    if enabled {
        let Some(cmd) = command_line() else { return };
        let data = crate::util::wide(&cmd);
        unsafe {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, Some(data.as_ptr() as _), (data.len() * 2) as u32);
        }
    } else {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE);
        }
    }
}

/// On first launch, opt in so the listener is there after a reboot. If the
/// exe moved, repoint the entry instead of leaving a dead one.
pub fn ensure_default() {
    let marker = crate::util::data_dir().join(".autostart-set");
    if !marker.exists() {
        set_enabled(true);
        let _ = std::fs::write(marker, b"1");
    } else if registered_value().is_some() && !is_enabled() {
        set_enabled(true);
    }
}
