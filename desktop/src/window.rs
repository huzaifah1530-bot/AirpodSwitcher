//! The management window: a Win32 window with a Mica backdrop hosting a
//! WebView2 view (`src/ui/`). Closing it hides it; Hop keeps running in the tray.
//!
//! Everything here runs on the tray thread (the UI thread). Window
//! procedures can be re-entered while Win32 calls are in progress, so shared
//! state is only ever borrowed briefly and never across calls that send
//! window messages.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetForegroundWindow, HICON, IMAGE_ICON, IsIconic, IsWindowVisible, KillTimer,
    LR_DEFAULTCOLOR, LoadImageW, MINMAXINFO, MessageBoxW, MB_ICONERROR, RegisterClassW, SM_CXICON, SM_CXSMICON, SPI_GETWORKAREA,
    SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetForegroundWindow, SetTimer,
    SetWindowPos, ShowWindow, SystemParametersInfoW, WINDOW_EX_STYLE, WM_ACTIVATE, WM_CLOSE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_THICKFRAME, WA_INACTIVE,
};
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::core::{BOOL, PCWSTR, w};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use crate::engine::{Engine, Op, Origin};
use crate::{autostart, firewall, install, server};

const CLASS: PCWSTR = w!("HopWindow");
/// Logical size at 100% scaling.
const WIDTH: i32 = 470;
const HEIGHT: i32 = 780;
const MIN_WIDTH: i32 = 420;
const MIN_HEIGHT: i32 = 560;
const REFRESH_TIMER: usize = 1;
const STYLE: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE =
    windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_THICKFRAME.0);

const HTML: &str = include_str!("ui/index.html");
const CSS: &str = include_str!("ui/style.css");
const JS: &str = include_str!("ui/app.js");

/// What the window shows besides the engine's state; some of it is slow to
/// read (the firewall enumerates every rule), so it's cached.
#[derive(Clone, Copy)]
struct System {
    firewall: firewall::Status,
    public_network: bool,
    checked: Option<Instant>,
}

struct Host {
    webview: WebView,
    _context: Box<WebContext>,
}

thread_local! {
    static ENGINE: RefCell<Option<Arc<Engine>>> = const { RefCell::new(None) };
    static HWND_CELL: Cell<isize> = const { Cell::new(0) };
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static READY: Cell<bool> = const { Cell::new(false) };
    /// Script to run once the page has loaded.
    static PENDING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SYSTEM: Cell<System> = const { Cell::new(System { firewall: firewall::Status::Unknown, public_network: false, checked: None }) };
    /// Set while the first-run firewall question is unanswered; the server waits for it.
    static FIREWALL_PENDING: Cell<bool> = const { Cell::new(false) };
}

fn engine() -> Arc<Engine> {
    ENGINE.with(|e| e.borrow().clone()).expect("window used before init")
}

fn hwnd() -> Option<HWND> {
    let raw = HWND_CELL.with(Cell::get);
    (raw != 0).then_some(HWND(raw as _))
}

/// Called once from the tray thread before anything else here.
pub fn init(engine: Arc<Engine>) {
    ENGINE.with(|e| *e.borrow_mut() = Some(engine));
}

pub fn is_visible() -> bool {
    hwnd().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() })
}

pub fn is_foreground() -> bool {
    hwnd().is_some_and(|h| unsafe { GetForegroundWindow() } == h)
}

/// Which sheet to open on top of the main view.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Pairing,
    Settings,
    Firewall,
}

impl Sheet {
    fn name(self) -> &'static str {
        match self {
            Sheet::Pairing => "pairing",
            Sheet::Settings => "settings",
            Sheet::Firewall => "firewall",
        }
    }
}

/// Holds the server back until the firewall question is answered.
pub fn defer_server_for_firewall() {
    FIREWALL_PENDING.with(|c| c.set(true));
}

fn release_server() {
    if FIREWALL_PENDING.with(|c| c.replace(false)) || !server::is_started() {
        server::ensure_started(&engine());
    }
}

/// Shows the window (creating it on first use) and optionally a sheet.
pub fn show(sheet: Option<Sheet>) {
    if hwnd().is_none() && !create() {
        return;
    }
    let Some(h) = hwnd() else { return };
    refresh_system(true);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        } else {
            let _ = ShowWindow(h, SW_SHOW);
        }
        let _ = SetForegroundWindow(h);
        SetTimer(Some(h), REFRESH_TIMER, 15_000, None);
    }
    push_state();
    if let Some(sheet) = sheet {
        script(&format!("hop.event({})", json!({ "type": "open", "sheet": sheet.name() })));
    }
}

pub fn hide() {
    if let Some(h) = hwnd() {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
            let _ = KillTimer(Some(h), REFRESH_TIMER);
        }
    }
    // Closing the window without answering the firewall question means "not now".
    release_server();
}

/// A transient message at the bottom of the window.
pub fn toast(title: &str, text: &str) {
    script(&format!("hop.event({})", json!({ "type": "toast", "title": title, "text": text })));
}

pub fn paired(name: &str) {
    script(&format!("hop.event({})", json!({ "type": "paired", "name": name })));
}

/// Sends the current state to the page (no-op while hidden or not yet created).
pub fn push_state() {
    if hwnd().is_none() {
        return;
    }
    script(&format!("hop.render({})", state_json()));
}

fn script(js: &str) {
    if !READY.with(Cell::get) {
        PENDING.with(|p| p.borrow_mut().push(js.to_string()));
        return;
    }
    HOST.with(|h| {
        if let Ok(host) = h.try_borrow()
            && let Some(host) = host.as_ref()
        {
            let _ = host.webview.evaluate_script(js);
        }
    });
}

fn refresh_system(force: bool) {
    let current = SYSTEM.with(Cell::get);
    if !force && current.checked.is_some_and(|t| t.elapsed().as_secs() < 10) {
        return;
    }
    SYSTEM.with(|s| {
        s.set(System { firewall: firewall::status(), public_network: firewall::on_public_network_only(), checked: Some(Instant::now()) })
    });
}

fn state_json() -> Value {
    let engine = engine();
    let s = engine.snapshot();
    let sys = SYSTEM.with(Cell::get);
    let device = |d: &crate::bt::BtAudioDevice| json!({ "id": d.id, "name": d.name, "kind": d.kind, "connected": d.connected });
    let address = (server::is_started() && engine.port() != 0)
        .then(|| crate::util::primary_ipv4().map(|ip| format!("{ip}:{}", engine.port())))
        .flatten();
    json!({
        "pcName": engine.desk_name,
        "version": crate::APP_VERSION,
        "mode": match install::mode() {
            install::Mode::Installed => "installed",
            install::Mode::Portable => "portable",
            install::Mode::Loose => "loose",
        },
        "location": std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        "dataDir": crate::util::data_dir().display().to_string(),
        "listening": server::is_started(),
        "address": address,
        "device": s.target.as_ref().map(device),
        "devices": s.devices.iter().map(device).collect::<Vec<_>>(),
        "busy": s.busy.map(Op::as_str),
        "pcPlaying": s.pc_playing,
        "volume": s.volume,
        "rules": s.rules,
        "autostart": autostart::is_enabled(),
        "phones": s.phones.iter().map(|p| json!({
            "id": p.device_id,
            "name": p.name,
            "pairedAt": p.paired_at,
            "online": s.online.contains(&p.device_id),
        })).collect::<Vec<_>>(),
        "pairing": s.pairing.as_ref().map(|p| json!({
            "code": p.code,
            "secondsLeft": p.seconds_left,
            "phoneName": p.phone_name,
        })),
        "firewall": match sys.firewall {
            firewall::Status::Allowed => "allowed",
            firewall::Status::Blocked => "blocked",
            firewall::Status::Unknown => "unknown",
        },
        "publicNetwork": sys.public_network,
    })
}

// ---- messages from the page -----------------------------------------------

fn on_ipc(body: &str) {
    let Ok(msg) = serde_json::from_str::<Value>(body) else { return };
    let engine = engine();
    let str_field = |k: &str| msg.get(k).and_then(Value::as_str).map(str::to_string);
    match msg.get("cmd").and_then(Value::as_str).unwrap_or_default() {
        "ready" => {
            READY.with(|r| r.set(true));
            push_state();
            let pending: Vec<String> = PENDING.with(|p| p.borrow_mut().drain(..).collect());
            for js in pending {
                script(&js);
            }
        }
        "connect" | "release" => {
            let op = if msg["cmd"] == "connect" { Op::Claim } else { Op::Release };
            engine.request(op, str_field("id"), Origin::Tray, None);
        }
        "select" => {
            if let Some(id) = str_field("id") {
                engine.set_preferred(&id);
            }
        }
        "pair" => engine.begin_pairing(None),
        "cancelPairing" => engine.cancel_pairing(),
        "forget" => {
            if let Some(id) = str_field("id") {
                engine.forget_phone(&id);
            }
        }
        "rules" => {
            if let Ok(rules) = serde_json::from_value(msg["rules"].clone()) {
                engine.set_rules(rules);
            }
        }
        "autostart" => {
            autostart::set_enabled(msg["on"].as_bool().unwrap_or(false));
            push_state();
        }
        "fixFirewall" => fix_firewall(),
        "firewallLater" => release_server(),
        "open" => match msg["target"].as_str().unwrap_or_default() {
            "bluetooth" => crate::util::shell_open("ms-settings:bluetooth"),
            "network" => crate::util::shell_open("ms-settings:network-status"),
            "sound" => crate::util::shell_open("ms-settings:sound"),
            "logs" => crate::util::shell_open(&crate::util::data_dir().display().to_string()),
            "releases" => crate::util::shell_open("https://github.com/huzaifah1530-bot/AirpodSwitcher/releases/latest"),
            _ => {}
        },
        "hide" => hide(),
        "quit" => crate::tray::quit(),
        _ => {}
    }
}

/// Asks for elevation on a worker thread, then reports back to the UI thread.
fn fix_firewall() {
    let window = hwnd().map(|h| h.0 as isize).unwrap_or(0);
    std::thread::spawn(move || {
        let _com = crate::util::ComGuard::multithreaded();
        let result = firewall::request_fix();
        crate::tray::post_from_worker(crate::tray::Worker::FirewallResult(result));
        let _ = window;
    });
}

/// Called on the UI thread with the elevated helper's outcome.
pub fn firewall_result(result: Result<(), String>) {
    refresh_system(true);
    release_server();
    match result {
        Ok(()) => {
            script(&format!("hop.event({})", json!({ "type": "firewallFixed" })));
            toast("Your iPhone can connect now", "Hop is allowed through Windows Firewall on private networks.");
        }
        Err(e) => {
            script(&format!("hop.event({})", json!({ "type": "firewallFailed", "text": e })));
        }
    }
    push_state();
}

// ---- the Win32 window ------------------------------------------------------

struct Parent(HWND);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = std::num::NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?;
        let handle = RawWindowHandle::Win32(Win32WindowHandle::new(raw));
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

fn supports_mica() -> bool {
    crate::util::windows_build() >= 22621
}

fn apply_theme(h: HWND) {
    let dark = BOOL::from(crate::util::apps_use_dark_theme());
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const BOOL as _, size_of::<BOOL>() as u32);
    }
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value as i64 * dpi as i64 / 96) as i32
}

fn load_icon(size_metric: windows::Win32::UI::WindowsAndMessaging::SYSTEM_METRICS_INDEX, dpi: u32) -> Option<HICON> {
    let instance = unsafe { GetModuleHandleW(None) }.ok()?;
    let size = unsafe { GetSystemMetricsForDpi(size_metric, dpi) };
    // Resource id 1 is the icon in res/hop.rc (MAKEINTRESOURCE(1)).
    #[allow(clippy::manual_dangling_ptr)]
    let id = PCWSTR(1 as *const u16);
    let handle = unsafe { LoadImageW(Some(instance.into()), id, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) }.ok()?;
    Some(HICON(handle.0))
}

fn create() -> bool {
    let dpi = unsafe { GetDpiForSystem() };
    let instance = match unsafe { GetModuleHandleW(None) } {
        Ok(i) => i,
        Err(_) => return false,
    };
    let hwnd = unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hIcon: load_icon(SM_CXICON, dpi).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class);

        // Size the client area, then centre on the work area.
        let mut rect = RECT { left: 0, top: 0, right: scale(WIDTH, dpi), bottom: scale(HEIGHT, dpi) };
        let _ = AdjustWindowRectExForDpi(&mut rect, STYLE, false, WINDOW_EX_STYLE(0), dpi);
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut RECT as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let x = work.left + ((work.right - work.left) - w).max(0) / 2;
        let y = work.top + ((work.bottom - work.top) - h).max(0) / 2;

        match CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Hop"), STYLE, x, y, w, h, None, None, Some(instance.into()), None) {
            Ok(h) => h,
            Err(_) => return false,
        }
    };
    HWND_CELL.with(|c| c.set(hwnd.0 as isize));

    unsafe {
        if let Some(small) = load_icon(SM_CXSMICON, dpi) {
            use windows::Win32::UI::WindowsAndMessaging::{ICON_SMALL, SendMessageW, WM_SETICON};
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small.0 as isize)));
        }
    }
    apply_theme(hwnd);
    let mica = supports_mica();
    if mica {
        unsafe {
            let backdrop = DWMSBT_MAINWINDOW;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as _, size_of_val(&backdrop) as u32);
            let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
        }
    }

    let page = HTML.replace("/*__CSS__*/", CSS).replace("/*__JS__*/", JS);
    let init = format!(
        "window.__HOP__ = {};",
        json!({ "mica": mica, "accent": crate::util::accent_color(), "dev": cfg!(debug_assertions) })
    );
    let data = {
        let base = if install::mode() == install::Mode::Portable {
            crate::util::data_dir()
        } else {
            std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(crate::util::data_dir).join("Hop")
        };
        base.join("WebView2")
    };
    let mut context = Box::new(WebContext::new(Some(data)));
    let built = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(page)
        .with_initialization_script(init)
        .with_transparent(mica)
        .with_bounds(client_bounds(hwnd))
        .with_devtools(cfg!(debug_assertions))
        .with_hotkeys_zoom(false)
        .with_browser_accelerator_keys(cfg!(debug_assertions))
        .with_default_context_menus(cfg!(debug_assertions))
        .with_ipc_handler(|request| on_ipc(request.body()))
        // Links open in the browser through IPC; never navigate the app itself.
        .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:"))
        .with_new_window_req_handler(|url, _| {
            crate::util::shell_open(&url);
            wry::NewWindowResponse::Deny
        })
        .build_as_child(&Parent(hwnd));

    match built {
        Ok(webview) => {
            HOST.with(|h| *h.borrow_mut() = Some(Host { webview, _context: context }));
            true
        }
        Err(e) => {
            crate::log!("window: WebView2 unavailable: {e}");
            HWND_CELL.with(|c| c.set(0));
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
                MessageBoxW(
                    None,
                    w!("Hop's window needs the Microsoft Edge WebView2 Runtime, which isn't installed.\n\nHop keeps working from the tray. Install WebView2 from microsoft.com/edge/webview2 to use the window."),
                    w!("Hop"),
                    MB_ICONERROR,
                );
            }
            false
        }
    }
}

fn client_bounds(hwnd: HWND) -> Rect {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    Rect {
        position: PhysicalPosition::new(0, 0).into(),
        size: PhysicalSize::new((rect.right - rect.left).max(1) as u32, (rect.bottom - rect.top).max(1) as u32).into(),
    }
}

fn resize_webview(hwnd: HWND) {
    let bounds = client_bounds(hwnd);
    HOST.with(|h| {
        if let Ok(host) = h.try_borrow()
            && let Some(host) = host.as_ref()
        {
            let _ = host.webview.set_bounds(bounds);
        }
    });
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            resize_webview(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            hide();
            LRESULT(0)
        }
        // The backdrop (Mica) shows through; never paint a background.
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let mut rect = RECT { left: 0, top: 0, right: scale(MIN_WIDTH, dpi), bottom: scale(MIN_HEIGHT, dpi) };
            unsafe {
                let _ = AdjustWindowRectExForDpi(&mut rect, STYLE, false, WINDOW_EX_STYLE(0), dpi);
            }
            info.ptMinTrackSize.x = rect.right - rect.left;
            info.ptMinTrackSize.y = rect.bottom - rect.top;
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE {
                refresh_system(false);
                push_state();
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER if wparam.0 == REFRESH_TIMER => {
            refresh_system(true);
            push_state();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            apply_theme(hwnd);
            script(&format!("hop.event({})", json!({ "type": "accent", "accent": crate::util::accent_color() })));
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
