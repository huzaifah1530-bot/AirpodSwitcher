#![cfg_attr(not(test), windows_subsystem = "windows")]

//! Hop for Windows. With no arguments it runs as a tray listener. A few
//! command-line verbs exist for diagnosing Bluetooth on a given machine:
//!
//!   hop-listener --list
//!   hop-listener --connect "AirPods"
//!   hop-listener --disconnect "AirPods"
//!   hop-listener --meter

#[cfg(windows)]
fn main() {
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    use windows::core::w;

    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(cli::run(&args));
    }

    // Opened straight from a downloaded zip: move to a permanent home first,
    // closing any Hop that's already running (it may be an older version).
    if !cfg!(debug_assertions) && hop::install::running_from_temp() {
        let lock = hop::install::take_instance_lock();
        if let Some(lock) = lock {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(lock);
            }
        }
        if let Err(e) = hop::install::install_and_relaunch() {
            let text = hop::util::wide(&format!("Hop couldn't install itself.\n\n{e}"));
            unsafe { MessageBoxW(None, windows::core::PCWSTR(text.as_ptr()), w!("Hop"), MB_ICONERROR) };
        }
        return;
    }

    // One listener per user session; a newly launched copy replaces the old one.
    let Some(_instance) = hop::install::take_instance_lock() else {
        return;
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _com = hop::util::ComGuard::apartment();
    hop::log!("Hop {} starting from {}", hop::APP_VERSION, std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default());

    // Fix the firewall before listening, so Windows' own prompt never appears
    // (dismissing that prompt is what silently blocks the iPhone).
    if hop::firewall::status() == hop::firewall::Status::Blocked {
        use windows::Win32::UI::WindowsAndMessaging::{IDOK, MB_ICONINFORMATION, MB_OKCANCEL};
        hop::log!("firewall: inbound connections are blocked");
        let text = w!(
            "Windows Firewall is blocking your iPhone from reaching Hop.\n\nChoose OK, then Yes when Windows asks, to allow Hop on private networks."
        );
        if unsafe { MessageBoxW(None, text, w!("Hop"), MB_OKCANCEL | MB_ICONINFORMATION) } == IDOK {
            match hop::firewall::request_fix() {
                Ok(()) => hop::log!("firewall: allow rule added"),
                Err(e) => hop::log!("firewall: not fixed: {e}"),
            }
        }
    }

    if !cfg!(debug_assertions) {
        // Don't register target\debug builds to run at login.
        hop::autostart::ensure_default();
    }
    let engine = hop::engine::Engine::new();
    if let Err(e) = hop::server::start(std::sync::Arc::clone(&engine)) {
        hop::log!("server failed to start: {e}");
        let text = hop::util::wide(&format!("Hop couldn't start listening on the network.\n\n{e}"));
        unsafe { MessageBoxW(None, windows::core::PCWSTR(text.as_ptr()), w!("Hop"), MB_ICONERROR) };
        return;
    }
    let monitor = std::sync::Arc::clone(&engine);
    std::thread::spawn(move || monitor.run_monitor());

    hop::tray::run(std::sync::Arc::clone(&engine));
    engine.stop();
    hop::log!("Hop stopped");
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Hop for Windows only runs on Windows.");
}

#[cfg(windows)]
mod cli {
    use hop::bt;
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

    pub fn run(args: &[String]) -> i32 {
        // The binary is a GUI app; borrow the terminal it was started from.
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let _com = hop::util::ComGuard::multithreaded();
        if args[0] == "--allow-firewall" {
            // Run elevated by the tray app; no console to talk to.
            return match hop::firewall::apply_allow_rule() {
                Ok(()) => 0,
                Err(e) => {
                    hop::log!("firewall: couldn't add rule: {}", e.message());
                    1
                }
            };
        }
        println!();
        match args[0].as_str() {
            "--list" => list(),
            "--connect" | "--disconnect" => switch(&args[0], args.get(1).map(String::as_str)),
            "--meter" => meter(),
            "--mixer" => {
                println!("Master volume: {:?}", hop::volume::master());
                for app in hop::volume::apps() {
                    println!("{:<8} {:<36} {:>4.0}%{}", app.id, app.name, app.level * 100.0, if app.muted { "  muted" } else { "" });
                }
                0
            }
            "--firewall" => {
                println!("Firewall: {:?}", hop::firewall::status());
                0
            }
            "--version" => {
                println!("Hop {}", hop::APP_VERSION);
                0
            }
            _ => {
                println!("usage: hop-listener [--list | --connect NAME | --disconnect NAME | --meter | --firewall | --version]");
                2
            }
        }
    }

    fn list() -> i32 {
        match bt::devices() {
            Ok(devices) if devices.is_empty() => {
                println!("No paired Bluetooth audio devices found.");
                0
            }
            Ok(devices) => {
                for d in devices {
                    let state = if d.connected { "connected" } else { "not connected" };
                    println!("{:<32} {:<12} {:<14} {}", d.name, d.kind, state, d.id);
                }
                0
            }
            Err(e) => {
                println!("Enumeration failed: {}", e.message());
                1
            }
        }
    }

    fn switch(verb: &str, query: Option<&str>) -> i32 {
        let Some(query) = query else {
            println!("Give part of the device name, e.g. {verb} AirPods");
            return 2;
        };
        let devices = bt::devices().unwrap_or_default();
        let q = query.to_lowercase();
        let Some(device) = devices.iter().find(|d| d.id == query || d.name.to_lowercase().contains(&q)) else {
            println!("No paired audio device matches \"{query}\". Try --list.");
            return 1;
        };
        let result = if verb == "--connect" { bt::connect(&device.id) } else { bt::disconnect(&device.id) };
        match result {
            Ok(()) => {
                println!("Request accepted for {}. Waiting…", device.name);
                let want = verb == "--connect";
                for _ in 0..30 {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    if bt::devices().unwrap_or_default().iter().any(|d| d.id == device.id && d.connected == want) {
                        println!("{} is now {}.", device.name, if want { "connected" } else { "disconnected" });
                        return 0;
                    }
                }
                println!("Timed out waiting for the state to change.");
                1
            }
            Err(e) => {
                println!("Failed: {e}");
                1
            }
        }
    }

    fn meter() -> i32 {
        let Ok(m) = hop::activity::Meter::new() else {
            println!("Audio meter unavailable.");
            return 1;
        };
        println!("Sampling the default output for 10 s (play something)…");
        for _ in 0..20 {
            let peak = m.peak();
            let bar = "#".repeat((peak * 40.0) as usize);
            println!("{peak:>6.3} {}{bar}", if peak > hop::activity::SILENCE { "playing " } else { "quiet   " });
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        0
    }
}
