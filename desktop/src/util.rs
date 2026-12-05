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

/// `%APPDATA%\Hop`, created on first use.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("Hop");
    let _ = std::fs::create_dir_all(&dir);
    dir
}
