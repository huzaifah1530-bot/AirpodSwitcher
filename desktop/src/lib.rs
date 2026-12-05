//! Hop for Windows.
//!
//! `link` is platform-neutral (and unit-tested anywhere). Everything else
//! talks to Windows: Bluetooth audio control, audio activity, mDNS, the tray.

pub mod link;

#[cfg(windows)]
pub mod activity;
#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
pub mod bt;
#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod firewall;
#[cfg(windows)]
pub mod icon;
#[cfg(windows)]
pub mod install;
#[cfg(windows)]
pub mod log;
#[cfg(windows)]
pub mod mdns;
#[cfg(windows)]
pub mod server;
#[cfg(windows)]
pub mod store;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod util;
#[cfg(windows)]
pub mod volume;
#[cfg(windows)]
pub mod window;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
