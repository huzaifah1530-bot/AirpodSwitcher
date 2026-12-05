//! The notification-area icon, its menu, and the UI thread's message loop.
//! Clicking the icon opens the management window (`window.rs`); the menu
//! keeps the everyday actions one right-click away.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetMessageW, HICON, HMENU, MF_DEFAULT, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_NULL, WM_SETTINGCHANGE, WNDCLASSW,
    WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::engine::{Engine, Op, Origin, Snapshot, UiEvent, spaced};
use crate::icon;
use crate::util::wide;
use crate::window::{self, Sheet};

const WM_TRAY: u32 = WM_APP + 1;
const WM_ENGINE: u32 = WM_APP + 2;
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const NIN_BALLOONUSERCLICK: u32 = 0x0405;
const ICON_ID: u32 = 1;

const ID_OPEN: u32 = 1;
const ID_ACTION: u32 = 2;
const ID_PAIR: u32 = 3;
const ID_SETTINGS: u32 = 4;
const ID_QUIT: u32 = 5;

/// Results from worker threads, delivered on the UI thread.
pub enum Worker {
    FirewallResult(Result<(), String>),
}

enum Event {
    Engine(UiEvent),
    Worker(Worker),
}

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

struct TrayIcon {
    hicon: Option<HICON>,
    state_key: Option<(bool, bool, bool)>,
}

thread_local! {
    static ICON: std::cell::RefCell<TrayIcon> = const { std::cell::RefCell::new(TrayIcon { hicon: None, state_key: None }) };
}

/// How the app should look right after starting.
pub struct Startup {
    pub open_window: bool,
    pub firewall_sheet: bool,
}

fn engine() -> &'static Arc<Engine> {
    ENGINE.get().expect("tray started without an engine")
}

fn hwnd() -> HWND {
    HWND(HWND_RAW.load(Ordering::SeqCst) as _)
}

fn copy_into<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut i = 0;
    for unit in s.encode_utf16().take(N - 1) {
        dst[i] = unit;
        i += 1;
    }
    dst[i] = 0;
}

fn base_data() -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd(), uID: ICON_ID, ..Default::default() }
}

fn status_line(s: &Snapshot) -> String {
    match (&s.target, s.busy) {
        (None, _) => "No Bluetooth headphones paired with this PC".into(),
        (Some(t), Some(Op::Claim)) => format!("Connecting {}…", t.name),
        (Some(t), Some(Op::Release)) => format!("Releasing {}…", t.name),
        (Some(t), None) if t.connected => format!("{} is on this PC", t.name),
        (Some(t), None) => format!("{} is on another device", t.name),
    }
}

/// Redraws the icon (only when its look changes) and updates the tooltip.
fn refresh_icon(adding: bool) {
    let snap = engine().snapshot();
    let connected = snap.target.as_ref().is_some_and(|t| t.connected);
    let busy = snap.busy.is_some();
    let light = icon::taskbar_is_light();
    let key = (connected, busy, light);

    let mut data = base_data();
    data.uFlags = NIF_TIP | NIF_SHOWTIP | NIF_MESSAGE;
    data.uCallbackMessage = WM_TRAY;
    copy_into(&mut data.szTip, &format!("Hop\n{}", status_line(&snap)));

    ICON.with(|cell| {
        let mut tray = cell.borrow_mut();
        if adding || tray.state_key != Some(key) {
            let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
            let opacity = if connected { 1.0 } else if busy { 0.8 } else { 0.5 };
            if let Some(new_icon) = icon::glyph_icon(icon::HEADPHONE, size, light, opacity) {
                if let Some(old) = tray.hicon.replace(new_icon) {
                    unsafe {
                        let _ = DestroyIcon(old);
                    }
                }
                tray.state_key = Some(key);
            }
        }
        if let Some(h) = tray.hicon {
            data.uFlags |= NIF_ICON;
            data.hIcon = h;
        }
    });

    unsafe {
        if adding {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        } else {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

fn show_balloon(title: &str, text: &str) {
    let mut data = base_data();
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    copy_into(&mut data.szInfoTitle, title);
    copy_into(&mut data.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

/// Shows a notice in the window when the user is looking at it, otherwise
/// as a Windows notification.
fn notify(title: &str, text: &str) {
    if window::is_visible() {
        window::toast(title, text);
    } else {
        show_balloon(title, text);
    }
}

fn append(menu: HMENU, id: u32, text: &str, enabled: bool, default: bool) {
    let mut flags = MF_STRING;
    if !enabled {
        flags |= MF_GRAYED;
    }
    if default {
        flags |= MF_DEFAULT;
    }
    let text = wide(text);
    unsafe {
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(text.as_ptr()));
    }
}

fn separator(menu: HMENU) {
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
}

fn show_menu() {
    let s = engine().snapshot();
    let menu = unsafe { CreatePopupMenu().expect("CreatePopupMenu") };
    append(menu, ID_OPEN, "Open Hop", true, true);
    separator(menu);
    append(menu, 0, &status_line(&s), false, false);
    if let Some(target) = &s.target {
        let label = if target.connected { "Release to iPhone".to_string() } else { format!("Connect {}", target.name) };
        append(menu, ID_ACTION, &label, s.busy.is_none(), false);
    }
    separator(menu);
    let pair = match &s.pairing {
        Some(p) => format!("Pairing code: {}", spaced(&p.code)),
        None => "Pair an iPhone…".to_string(),
    };
    append(menu, ID_PAIR, &pair, true, false);
    append(menu, ID_SETTINGS, "Settings…", true, false);
    separator(menu);
    append(menu, ID_QUIT, "Quit Hop", true, false);

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd());
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, Some(0), hwnd(), None);
        let _ = PostMessageW(Some(hwnd()), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

fn on_command(id: u32) {
    let e = engine();
    match id {
        ID_OPEN => window::show(None),
        ID_ACTION => {
            if let Some(t) = &e.snapshot().target {
                let op = if t.connected { Op::Release } else { Op::Claim };
                e.request(op, Some(t.id.clone()), Origin::Tray, None);
            }
        }
        ID_PAIR => {
            if e.snapshot().pairing.is_none() {
                e.begin_pairing(None);
            } else {
                window::show(Some(Sheet::Pairing));
            }
        }
        ID_SETTINGS => window::show(Some(Sheet::Settings)),
        ID_QUIT => quit(),
        _ => {}
    }
}

/// Exits Hop.
pub fn quit() {
    unsafe {
        let _ = DestroyWindow(hwnd());
    }
}

fn push(event: Event) {
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push_back(event);
    unsafe {
        let _ = PostMessageW(Some(hwnd()), WM_ENGINE, WPARAM(0), LPARAM(0));
    }
}

/// Queues an engine event for the UI thread. Safe to call from any thread.
fn post_event(event: UiEvent) {
    push(Event::Engine(event));
}

/// Hands a worker thread's result to the UI thread.
pub fn post_from_worker(result: Worker) {
    push(Event::Worker(result));
}

fn drain_events() {
    let events: Vec<Event> = EVENTS.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
    let mut refresh = false;
    for event in events {
        match event {
            Event::Engine(UiEvent::Refresh) => refresh = true,
            Event::Engine(UiEvent::Balloon { title, text }) => notify(&title, &text),
            Event::Engine(UiEvent::PairingStarted { phone_name }) => {
                window::show(Some(Sheet::Pairing));
                // Windows may refuse to bring a background app forward; make
                // sure the code is visible somewhere.
                if !window::is_foreground()
                    && let Some(p) = engine().snapshot().pairing
                {
                    let who = phone_name.unwrap_or_else(|| "your iPhone".into());
                    show_balloon(&format!("Pairing code: {}", spaced(&p.code)), &format!("Enter this code in Hop on {who}."));
                }
            }
            Event::Engine(UiEvent::Paired { name }) => {
                if window::is_visible() {
                    window::paired(&name);
                } else {
                    show_balloon(&format!("{name} is paired"), "You can switch your AirPods from your iPhone now.");
                }
            }
            Event::Worker(Worker::FirewallResult(result)) => window::firewall_result(result),
        }
    }
    if refresh {
        refresh_icon(false);
        window::push_state();
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is in the low word of lParam.
            match (lparam.0 as u32) & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => window::show(None),
                WM_CONTEXTMENU => show_menu(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_ENGINE => {
            drain_events();
            LRESULT(0)
        }
        m if m == crate::install::WM_SHOW_WINDOW => {
            window::show(None);
            LRESULT(0)
        }
        WM_COMMAND => {
            on_command((wparam.0 & 0xFFFF) as u32);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // Taskbar theme changes arrive as "ImmersiveColorSet".
            refresh_icon(false);
            LRESULT(0)
        }
        WM_CLOSE => {
            // Sent by `Hop.exe --quit`, the installer, or a newer copy taking over.
            quit();
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &base_data());
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        m if Some(&m) == TASKBAR_CREATED.get() => {
            // Explorer restarted; our icon is gone.
            refresh_icon(true);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Creates the tray icon and runs the message loop until "Quit Hop".
pub fn run(engine: Arc<Engine>, startup: Startup) {
    let _ = ENGINE.set(Arc::clone(&engine));
    window::init(Arc::clone(&engine));
    unsafe {
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let instance = GetModuleHandleW(None).expect("module handle");
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: crate::install::WINDOW_CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            crate::install::WINDOW_CLASS,
            w!("Hop"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .expect("tray window");
        HWND_RAW.store(window.0 as isize, Ordering::SeqCst);
    }

    engine.set_ui(post_event);
    refresh_icon(true);
    if startup.firewall_sheet {
        window::defer_server_for_firewall();
        window::show(Some(Sheet::Firewall));
    } else if startup.open_window {
        window::show(None);
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    ICON.with(|cell| {
        if let Some(h) = cell.borrow_mut().hicon.take() {
            unsafe {
                let _ = DestroyIcon(h);
            }
        }
    });
}
