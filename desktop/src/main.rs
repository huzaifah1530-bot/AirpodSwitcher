#![cfg_attr(not(test), windows_subsystem = "windows")]

//! Hop for Windows. With no arguments it opens its window and lives in the
//! tray; `--background` (used at login) starts in the tray only.
//!
//! Other verbs, for the installer and for diagnosing Bluetooth:
//!
//!   Hop --quit              close a running Hop
//!   Hop --uninstall         remove Start-with-Windows and close Hop
//!   Hop --list              paired Bluetooth audio devices
//!   Hop --connect AirPods   / --disconnect AirPods
//!   Hop --meter             audio-activity readings
//!   Hop --mixer             per-app volumes
//!   Hop --firewall          firewall status

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let background = args.iter().any(|a| a == hop::autostart::BACKGROUND_FLAG);
    if args.iter().any(|a| a != hop::autostart::BACKGROUND_FLAG) {
        std::process::exit(cli::run(&args));
    }
    gui(background);
}

#[cfg(windows)]
fn gui(background: bool) {
    use hop::install::{self, Instance, Mode};
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MessageBoxW};
    use windows::core::w;

    let message = |text: &str, icon| {
        let text = hop::util::wide(text);
        unsafe { MessageBoxW(None, windows::core::PCWSTR(text.as_ptr()), w!("Hop"), icon) };
    };

    let mode = install::mode();
    if !cfg!(debug_assertions) && install::running_from_temp() {
        if mode == Mode::Portable {
            // Its data folder would vanish with the Temp folder.
            message("Extract HopPortable.exe from the zip first, then run it from the folder you extracted it to.", MB_ICONINFORMATION);
            return;
        }
        // A bare exe opened from a zip: install it properly instead.
        install::quit_running();
        if let Err(e) = install::install_and_relaunch() {
            message(&format!("Hop couldn't install itself.\n\n{e}"), MB_ICONERROR);
        }
        return;
    }

    // Launching Hop again just brings the running one forward; a different
    // copy (an upgrade, or portable vs installed) takes over from it.
    let _instance = match install::acquire() {
        Instance::Primary(handle) => handle,
        Instance::AlreadyRunning | Instance::Busy => return,
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _com = hop::util::ComGuard::apartment();
    hop::log!("Hop {} starting ({mode:?}) from {}", hop::APP_VERSION, std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default());

    if mode == Mode::Installed {
        install::remove_legacy_files();
    }
    if mode != Mode::Portable && !cfg!(debug_assertions) {
        // Portable copies and dev builds don't register themselves at login.
        hop::autostart::ensure_default();
    }

    let engine = hop::engine::Engine::new();
    // Listening without a firewall rule makes Windows show its own prompt,
    // and dismissing that blocks the iPhone for good. So when the rule is
    // missing, Hop asks first and only then starts the server.
    let firewall_ok = hop::firewall::status() != hop::firewall::Status::Blocked;
    if firewall_ok {
        hop::server::ensure_started(&engine);
    } else {
        hop::log!("firewall: inbound connections are blocked; asking before listening");
    }
    let monitor = std::sync::Arc::clone(&engine);
    std::thread::spawn(move || monitor.run_monitor());

    hop::tray::run(
        std::sync::Arc::clone(&engine),
        hop::tray::Startup { open_window: !background, firewall_sheet: !firewall_ok },
    );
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
        match args[0].as_str() {
            "--quit" => return if hop::install::quit_running() { 0 } else { 1 },
            "--uninstall" => {
                hop::autostart::remove_if_ours();
                return if hop::install::quit_running() { 0 } else { 1 };
            }
            _ => {}
        }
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
                println!(
                    "usage: Hop [--background | --quit | --uninstall | --list | --connect NAME | --disconnect NAME | --meter | --mixer | --firewall | --version]"
                );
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
