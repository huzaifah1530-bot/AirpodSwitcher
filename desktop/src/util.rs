use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::PathBuf;

use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
use windows::core::{PCWSTR, PWSTR};

/// Null-terminated UTF-16 buffer for Win32 calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Keeps COM initialised for the lifetime of the guard on this thread.
pub struct ComGuard(());

impl ComGuard {
    pub fn multithreaded() -> Self {
        // S_FALSE (already initialised) is fine; anything else is not recoverable.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().expect("COM init") };
        ComGuard(())
    }

    pub fn apartment() -> Self {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().expect("COM init") };
        ComGuard(())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Copies a COM-allocated string and frees the original.
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

pub fn pcwstr(buf: &[u16]) -> PCWSTR {
    PCWSTR(buf.as_ptr())
}

/// The PC's NetBIOS-style name, e.g. `HUZAIFAH-PC`.
pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".into())
}

/// The IPv4 address of the interface that carries the default route. No
/// packets are sent; `connect` on UDP only selects a route.
pub fn primary_ipv4() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?; // TEST-NET-1, never routed anywhere real
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// `%APPDATA%\Hop` (or `HopData` next to a portable copy), created on first use.
pub fn data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = crate::install::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        dir
    })
    .clone()
}

/// Full path of a running process's executable.
pub fn process_path(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Reads a REG_DWORD from HKCU (or HKLM when `machine`).
pub fn reg_dword(machine: bool, key: &str, value: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    let (key, value) = (wide(key), wide(value));
    let mut data = 0u32;
    let mut size = 4u32;
    let root = if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
    let status = unsafe {
        RegGetValueW(root, pcwstr(&key), pcwstr(&value), RRF_RT_REG_DWORD, None, Some(&mut data as *mut u32 as _), Some(&mut size))
    };
    status.is_ok().then_some(data)
}

/// Reads a REG_SZ from HKLM.
pub fn reg_machine_string(key: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let (key, value) = (wide(key), wide(value));
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, pcwstr(&key), pcwstr(&value), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size))
    };
    status.is_ok().then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

/// Windows build number, e.g. 26100.
pub fn windows_build() -> u32 {
    reg_machine_string(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// True when apps use the dark theme.
pub fn apps_use_dark_theme() -> bool {
    reg_dword(false, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme") == Some(0)
}

/// The Windows accent colour as `#rrggbb`.
pub fn accent_color() -> String {
    // Stored as 0xAABBGGRR.
    reg_dword(false, r"Software\Microsoft\Windows\DWM", "AccentColor")
        .map(|abgr| format!("#{:02x}{:02x}{:02x}", abgr & 0xff, (abgr >> 8) & 0xff, (abgr >> 16) & 0xff))
        .unwrap_or_else(|| "#0067c0".into())
}

/// Opens a URL, `ms-settings:` page or folder with its default handler.
pub fn shell_open(target: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = wide(target);
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), pcwstr(&target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}
