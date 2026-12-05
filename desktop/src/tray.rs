//! The notification-area icon and its menu. This is the only UI on Windows.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, ShellExecuteW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetMessageW, HICON, HMENU, IDYES, MB_ICONQUESTION, MB_YESNO, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SW_SHOWNORMAL, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE,
    WM_APP, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_SETTINGCHANGE, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use crate::autostart;
use crate::engine::{Engine, Op, Origin, Snapshot, UiEvent, spaced};
use crate::{firewall, icon};
use crate::link::proto::Rules;
use crate::util::wide;

const WM_TRAY: u32 = WM_APP + 1;
const WM_ENGINE: u32 = WM_APP + 2;
const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const ICON_ID: u32 = 1;

const ID_ACTION: u32 = 1;
const ID_PAIR: u32 = 2;
const ID_AUTO_CLAIM: u32 = 3;
const ID_MAKE_DEFAULT: u32 = 4;
const ID_AUTOSTART: u32 = 5;
const ID_OPEN_FOLDER: u32 = 6;
const ID_QUIT: u32 = 7;
const ID_FIREWALL: u32 = 8;
const ID_DEVICE_BASE: u32 = 100;
const ID_FORGET_BASE: u32 = 200;
const ID_IDLE_BASE: u32 = 300;
/// "Release after silence" choices, in minutes. 0 = off.
const IDLE_CHOICES: [u32; 5] = [0, 5, 10, 30, 60];

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
static EVENTS: Mutex<VecDeque<UiEvent>> = Mutex::new(VecDeque::new());
static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

struct TrayIcon {
    hicon: Option<HICON>,
    state_key: Option<(bool, bool, bool)>,
}

thread_local! {
    static ICON: std::cell::RefCell<TrayIcon> = const { std::cell::RefCell::new(TrayIcon { hicon: None, state_key: None }) };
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
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd(),
        uID: ICON_ID,
        ..Default::default()
    }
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
                    unsafe { let _ = DestroyIcon(old); }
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

fn append(menu: HMENU, id: u32, text: &str, checked: bool, enabled: bool) {
    let mut flags = MF_STRING;
    if checked {
        flags |= MF_CHECKED;
    }
    if !enabled {
        flags |= MF_GRAYED;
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

fn submenu(menu: HMENU, sub: HMENU, text: &str) {
    let text = wide(text);
    unsafe {
        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(text.as_ptr()));
    }
}

fn build_menu(s: &Snapshot) -> HMENU {
    let menu = unsafe { CreatePopupMenu().expect("CreatePopupMenu") };

    // Connectivity problems first: nothing else works until they're fixed.
    let mut warned = false;
    if firewall::status() == firewall::Status::Blocked {
        append(menu, ID_FIREWALL, "Allow iPhone through Windows Firewall…", false, true);
        warned = true;
    }
    if firewall::on_public_network_only() {
        append(menu, 0, "This network is set to Public, so your iPhone can't connect", false, false);
        warned = true;
    }
    if warned {
        separator(menu);
    }

    append(menu, 0, &status_line(s), false, false);
    if let Some(target) = &s.target {
        let label = if target.connected { "Release to iPhone".to_string() } else { format!("Connect {} to this PC", target.name) };
        append(menu, ID_ACTION, &label, false, s.busy.is_none());
    }
    if s.devices.len() > 1 {
        let sub = unsafe { CreatePopupMenu().expect("CreatePopupMenu") };
        for (i, d) in s.devices.iter().enumerate() {
            let selected = s.target.as_ref().is_some_and(|t| t.id == d.id);
            append(sub, ID_DEVICE_BASE + i as u32, &d.name, selected, true);
        }
        submenu(menu, sub, "Headphones");
    }

    separator(menu);
    if let Some(code) = &s.pairing_code {
        append(menu, 0, &format!("Pairing code: {}", spaced(code)), false, false);
    }
    append(menu, ID_PAIR, "Pair an iPhone…", false, true);
    if !s.phones.is_empty() {
        let sub = unsafe { CreatePopupMenu().expect("CreatePopupMenu") };
        for (i, p) in s.phones.iter().enumerate() {
            append(sub, ID_FORGET_BASE + i as u32, &format!("Forget {}…", p.name), false, true);
        }
        let label = if s.phones_online > 0 { "Paired iPhones (connected)" } else { "Paired iPhones" };
        submenu(menu, sub, label);
    }

    separator(menu);
    append(menu, ID_AUTO_CLAIM, "Connect when this PC plays audio", s.rules.auto_claim, true);
    let idle = unsafe { CreatePopupMenu().expect("CreatePopupMenu") };
    for (i, minutes) in IDLE_CHOICES.iter().enumerate() {
        let on = if *minutes == 0 { !s.rules.auto_release } else { s.rules.auto_release && s.rules.idle_minutes == *minutes };
        let label = if *minutes == 0 { "Never".to_string() } else { format!("After {minutes} minutes") };
        append(idle, ID_IDLE_BASE + i as u32, &label, on, true);
    }
    submenu(menu, idle, "Release when this PC is quiet");
    append(menu, ID_MAKE_DEFAULT, "Make default output when connected", s.rules.make_default, true);
    append(menu, ID_AUTOSTART, "Start with Windows", autostart::is_enabled(), true);

    separator(menu);
    append(menu, ID_OPEN_FOLDER, "Open log folder", false, true);
    append(menu, ID_QUIT, "Quit Hop", false, true);
    menu
}

fn show_menu() {
    let snap = engine().snapshot();
    let menu = build_menu(&snap);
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

fn update_rules(f: impl FnOnce(&mut Rules)) {
    let mut rules = engine().snapshot().rules;
    f(&mut rules);
    engine().set_rules(rules);
}

fn on_command(id: u32) {
    let e = engine();
    let snap = e.snapshot();
    match id {
        ID_ACTION => {
            if let Some(t) = &snap.target {
                let op = if t.connected { Op::Release } else { Op::Claim };
                e.request(op, Some(t.id.clone()), Origin::Tray, None);
            }
        }
        ID_PAIR => e.begin_pairing(None),
        ID_FIREWALL => {
            std::thread::spawn(|| {
                let _com = crate::util::ComGuard::multithreaded();
                let event = match firewall::request_fix() {
                    Ok(()) => UiEvent::Balloon {
                        title: "Your iPhone can connect now".into(),
                        text: "Hop is allowed through Windows Firewall on private networks.".into(),
                    },
                    Err(e) => UiEvent::Balloon { title: "Firewall not changed".into(), text: e },
                };
                post_event(event);
            });
        }
        ID_AUTO_CLAIM => update_rules(|r| r.auto_claim = !r.auto_claim),
        ID_MAKE_DEFAULT => update_rules(|r| r.make_default = !r.make_default),
        ID_AUTOSTART => autostart::set_enabled(!autostart::is_enabled()),
        ID_OPEN_FOLDER => {
            let dir = wide(&crate::util::data_dir().to_string_lossy());
            unsafe {
                ShellExecuteW(None, w!("open"), PCWSTR(dir.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
        }
        ID_QUIT => unsafe {
            let _ = DestroyWindow(hwnd());
        },
        id if (ID_DEVICE_BASE..ID_DEVICE_BASE + 100).contains(&id) => {
            if let Some(d) = snap.devices.get((id - ID_DEVICE_BASE) as usize) {
                e.set_preferred(&d.id);
            }
        }
        id if (ID_FORGET_BASE..ID_FORGET_BASE + 100).contains(&id) => {
            if let Some(p) = snap.phones.get((id - ID_FORGET_BASE) as usize) {
                let text = wide(&format!("Forget {}? It will need to pair again to switch your AirPods.", p.name));
                let answer = unsafe { MessageBoxW(Some(hwnd()), PCWSTR(text.as_ptr()), w!("Hop"), MB_YESNO | MB_ICONQUESTION) };
                if answer == IDYES {
                    e.forget_phone(&p.device_id);
                }
            }
        }
        id if (ID_IDLE_BASE..ID_IDLE_BASE + IDLE_CHOICES.len() as u32).contains(&id) => {
            let minutes = IDLE_CHOICES[(id - ID_IDLE_BASE) as usize];
            update_rules(|r| {
                r.auto_release = minutes > 0;
                if minutes > 0 {
                    r.idle_minutes = minutes;
                }
            });
        }
        _ => {}
    }
}

/// Queues an event for the tray thread. Safe to call from any thread.
fn post_event(event: UiEvent) {
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push_back(event);
    unsafe {
        let _ = PostMessageW(Some(hwnd()), WM_ENGINE, WPARAM(0), LPARAM(0));
    }
}

fn drain_events() {
    let events: Vec<UiEvent> = EVENTS.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
    let mut refresh = false;
    for event in events {
        match event {
            UiEvent::Refresh => refresh = true,
            UiEvent::Balloon { title, text } => show_balloon(&title, &text),
        }
    }
    if refresh {
        refresh_icon(false);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is in the low word of lParam.
            let event = (lparam.0 as u32) & 0xFFFF;
            if matches!(event, WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP) {
                show_menu();
            }
            LRESULT(0)
        }
        WM_ENGINE => {
            drain_events();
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
pub fn run(engine: Arc<Engine>) {
    let _ = ENGINE.set(Arc::clone(&engine));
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

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    ICON.with(|cell| {
        if let Some(h) = cell.borrow_mut().hicon.take() {
            unsafe { let _ = DestroyIcon(h); }
        }
    });
}
