//! The listener's brain: current device state, the switching rules, pairing,
//! and fan-out of state to connected phones and the tray.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::activity::{Debounce, Meter, SILENCE};
use crate::bt::{self, BtAudioDevice};
use crate::link::crypto::{KeyPair, random};
use crate::link::proto::{DeskMsg, DeviceInfo, PhoneMsg, Rules};
use crate::store::{self, Config, PairedPhone};
use crate::util::ComGuard;

const PAIRING_TTL: Duration = Duration::from_secs(180);
const MAX_CODE_ATTEMPTS: u8 = 5;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// Don't retry an automatic connect more often than this.
const AUTO_CLAIM_COOLDOWN: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_millis(500);
/// 2 s of sound before "playing", 3 s of silence before "quiet".
const PLAYING_AFTER_TICKS: u32 = 4;
const QUIET_AFTER_TICKS: u32 = 6;
const DEVICE_REFRESH_TICKS: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Claim,
    Release,
}

impl Op {
    pub fn as_str(self) -> &'static str {
        match self {
            Op::Claim => "claim",
            Op::Release => "release",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Phone,
    Tray,
    Auto,
}

pub enum UiEvent {
    Refresh,
    /// A short notice: shown in the window if it's open, otherwise as a notification.
    Balloon { title: String, text: String },
    /// A code is showing; the window should open with the pairing sheet.
    PairingStarted { phone_name: Option<String> },
    /// A phone finished pairing.
    Paired { name: String },
}

struct Pairing {
    code: String,
    expires: Instant,
    failures: u8,
    phone_name: Option<String>,
}

/// The code currently on screen.
#[derive(Clone)]
pub struct PairingInfo {
    pub code: String,
    pub seconds_left: u64,
    pub phone_name: Option<String>,
}

#[derive(Default)]
struct Live {
    devices: Vec<BtAudioDevice>,
    pc_playing: bool,
    busy: Option<Op>,
    /// Set when the AirPods are released while the PC is still playing, so
    /// that ongoing audio doesn't immediately pull them back. Cleared by the
    /// next stretch of silence.
    suppress_auto_claim: bool,
    last_auto_claim: Option<Instant>,
    quiet_since: Option<Instant>,
    auto_released_this_quiet: bool,
    pairing: Option<Pairing>,
    /// Master volume as last read or set; pushed to phones when it changes.
    volume: Option<f32>,
}

/// What the tray menu needs to draw itself.
pub struct Snapshot {
    pub devices: Vec<BtAudioDevice>,
    pub target: Option<BtAudioDevice>,
    pub pc_playing: bool,
    pub busy: Option<Op>,
    pub rules: Rules,
    pub pairing: Option<PairingInfo>,
    pub phones: Vec<PairedPhone>,
    /// Device ids of phones connected right now.
    pub online: Vec<String>,
    pub volume: Option<f32>,
}

struct Client {
    device_id: String,
    tx: Sender<DeskMsg>,
}

pub struct Engine {
    pub desk_id: String,
    pub desk_name: String,
    key: KeyPair,
    phones: Mutex<Vec<PairedPhone>>,
    config: Mutex<Config>,
    live: Mutex<Live>,
    clients: Mutex<HashMap<u64, Client>>,
    next_client: AtomicU64,
    port: std::sync::atomic::AtomicU16,
    ui: OnceLock<Box<dyn Fn(UiEvent) + Send + Sync>>,
    stopping: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Six digits, uniformly distributed (rejection sampling avoids modulo bias).
fn pairing_code() -> String {
    loop {
        let n = u32::from_be_bytes(random::<4>());
        if n < u32::MAX - (u32::MAX % 1_000_000) {
            return format!("{:06}", n % 1_000_000);
        }
    }
}

/// "123456" → "123 456", the way verification codes are usually shown.
pub fn spaced(code: &str) -> String {
    format!("{} {}", &code[..3], &code[3..])
}

fn pick_target(devices: &[BtAudioDevice], preferred: Option<&str>, requested: Option<&str>) -> Option<BtAudioDevice> {
    let by_id = |id: &str| devices.iter().find(|d| d.id == id).cloned();
    requested
        .and_then(by_id)
        .or_else(|| preferred.and_then(by_id))
        .or_else(|| devices.iter().find(|d| d.is_airpods()).cloned())
        .or_else(|| devices.first().cloned())
}

impl Engine {
    pub fn new() -> Arc<Self> {
        let identity = store::load_identity();
        let devices = bt::devices().unwrap_or_else(|e| {
            crate::log!("bt: initial enumeration failed: {}", e.message());
            Vec::new()
        });
        Arc::new(Self {
            desk_id: identity.desk_id,
            desk_name: crate::util::computer_name(),
            key: identity.key,
            phones: Mutex::new(identity.phones),
            config: Mutex::new(store::load_config()),
            live: Mutex::new(Live { devices, ..Live::default() }),
            clients: Mutex::new(HashMap::new()),
            next_client: AtomicU64::new(1),
            port: std::sync::atomic::AtomicU16::new(0),
            ui: OnceLock::new(),
            stopping: AtomicBool::new(false),
        })
    }

    pub fn key(&self) -> &KeyPair {
        &self.key
    }

    /// TCP port the server listens on; 0 until it has started.
    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
        self.ui(UiEvent::Refresh);
    }

    pub fn set_ui(&self, f: impl Fn(UiEvent) + Send + Sync + 'static) {
        let _ = self.ui.set(Box::new(f));
    }

    fn ui(&self, event: UiEvent) {
        if let Some(f) = self.ui.get() {
            f(event);
        }
    }

    fn balloon(&self, title: impl Into<String>, text: impl Into<String>) {
        self.ui(UiEvent::Balloon { title: title.into(), text: text.into() });
    }

    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        lock(&self.clients).clear();
    }

    /// Hop's own notice, routed by the tray to the window or a notification.
    pub fn notice(&self, title: impl Into<String>, text: impl Into<String>) {
        self.balloon(title, text);
    }

    // ---- state ---------------------------------------------------------

    pub fn snapshot(&self) -> Snapshot {
        let config = lock(&self.config).clone();
        let live = lock(&self.live);
        Snapshot {
            target: pick_target(&live.devices, config.preferred_id.as_deref(), None),
            devices: live.devices.clone(),
            pc_playing: live.pc_playing,
            busy: live.busy,
            rules: config.rules,
            pairing: live.pairing.as_ref().filter(|p| p.expires > Instant::now()).map(|p| PairingInfo {
                code: p.code.clone(),
                seconds_left: p.expires.saturating_duration_since(Instant::now()).as_secs(),
                phone_name: p.phone_name.clone(),
            }),
            phones: lock(&self.phones).clone(),
            online: lock(&self.clients).values().map(|c| c.device_id.clone()).collect(),
            volume: live.volume,
        }
    }

    pub fn state_msg(&self) -> DeskMsg {
        let config = lock(&self.config).clone();
        let live = lock(&self.live);
        let preferred = pick_target(&live.devices, config.preferred_id.as_deref(), None).map(|d| d.id);
        DeskMsg::State {
            desk_name: self.desk_name.clone(),
            devices: live
                .devices
                .iter()
                .map(|d| DeviceInfo { id: d.id.clone(), name: d.name.clone(), kind: d.kind.to_string(), on_pc: d.connected })
                .collect(),
            preferred_id: preferred,
            pc_playing: live.pc_playing,
            rules: config.rules,
            busy: live.busy.map(|op| op.as_str().to_string()),
            app_version: crate::APP_VERSION.to_string(),
            volume: live.volume,
        }
    }

    /// Pushes fresh state to every phone and redraws the tray.
    pub fn changed(&self) {
        let msg = self.state_msg();
        lock(&self.clients).retain(|_, c| c.tx.send(msg.clone()).is_ok());
        self.ui(UiEvent::Refresh);
    }

    fn refresh_devices(&self) -> bool {
        match bt::devices() {
            Ok(devices) => {
                let mut live = lock(&self.live);
                if live.devices != devices {
                    live.devices = devices;
                    return true;
                }
                false
            }
            Err(e) => {
                crate::log!("bt: enumeration failed: {}", e.message());
                false
            }
        }
    }

    pub fn register_client(&self, device_id: &str, tx: Sender<DeskMsg>) -> u64 {
        let id = self.next_client.fetch_add(1, Ordering::Relaxed);
        lock(&self.clients).insert(id, Client { device_id: device_id.to_string(), tx });
        self.ui(UiEvent::Refresh);
        id
    }

    pub fn unregister_client(&self, id: u64) {
        lock(&self.clients).remove(&id);
        self.ui(UiEvent::Refresh);
    }

    // ---- pairing -------------------------------------------------------

    pub fn phone(&self, device_id: &str) -> Option<PairedPhone> {
        lock(&self.phones).iter().find(|p| p.device_id == device_id).cloned()
    }

    /// Shows a code (reusing the current one if it's still valid).
    pub fn begin_pairing(&self, phone_name: Option<&str>) {
        let code = {
            let mut live = lock(&self.live);
            match live.pairing.as_mut() {
                Some(p) if p.expires > Instant::now() => {
                    if phone_name.is_some() {
                        p.phone_name = phone_name.map(str::to_string);
                    }
                    p.code.clone()
                }
                _ => {
                    let code = pairing_code();
                    live.pairing = Some(Pairing {
                        code: code.clone(),
                        expires: Instant::now() + PAIRING_TTL,
                        failures: 0,
                        phone_name: phone_name.map(str::to_string),
                    });
                    code
                }
            }
        };
        if cfg!(debug_assertions) {
            // Lets examples/phone_sim.rs pair without a human. Never in release builds.
            crate::log!("pairing: debug code {code}");
        }
        self.ui(UiEvent::PairingStarted { phone_name: phone_name.map(str::to_string) });
        self.ui(UiEvent::Refresh);
    }

    /// Withdraws the code on screen (the user closed the pairing sheet).
    pub fn cancel_pairing(&self) {
        lock(&self.live).pairing = None;
        self.ui(UiEvent::Refresh);
    }

    pub fn active_code(&self) -> Option<String> {
        let live = lock(&self.live);
        live.pairing.as_ref().filter(|p| p.expires > Instant::now()).map(|p| p.code.clone())
    }

    pub fn pairing_failed(&self) {
        let mut live = lock(&self.live);
        if let Some(p) = live.pairing.as_mut() {
            p.failures += 1;
            if p.failures >= MAX_CODE_ATTEMPTS {
                live.pairing = None;
                drop(live);
                self.balloon("Pairing cancelled", "Too many wrong codes. Start again from your iPhone.");
                self.ui(UiEvent::Refresh);
            }
        }
    }

    pub fn complete_pairing(&self, device_id: &str, name: &str, public: &str) {
        lock(&self.live).pairing = None;
        {
            let mut phones = lock(&self.phones);
            phones.retain(|p| p.device_id != device_id);
            phones.push(PairedPhone {
                device_id: device_id.into(),
                name: name.into(),
                public: public.into(),
                paired_at: store::now_secs(),
            });
        }
        self.save_identity();
        crate::log!("pairing: paired {name}");
        self.ui(UiEvent::Paired { name: name.to_string() });
        self.ui(UiEvent::Refresh);
    }

    pub fn forget_phone(&self, device_id: &str) {
        lock(&self.phones).retain(|p| p.device_id != device_id);
        self.save_identity();
        self.ui(UiEvent::Refresh);
    }

    fn save_identity(&self) {
        store::save_identity(&store::Identity {
            desk_id: self.desk_id.clone(),
            key: KeyPair::from_secret(self.key.secret_bytes()),
            phones: lock(&self.phones).clone(),
        });
    }

    // ---- settings ------------------------------------------------------

    pub fn set_rules(&self, rules: Rules) {
        {
            let mut config = lock(&self.config);
            config.rules = rules.sanitized();
            store::save_config(&config);
        }
        self.changed();
    }

    pub fn set_preferred(&self, device_id: &str) {
        {
            let mut config = lock(&self.config);
            config.preferred_id = Some(device_id.to_string());
            store::save_config(&config);
        }
        self.changed();
    }

    // ---- phone messages ------------------------------------------------

    pub fn handle_phone(self: &Arc<Self>, msg: PhoneMsg, reply: &Sender<DeskMsg>, phone_id: &str) {
        match msg {
            PhoneMsg::Status => {
                let _ = reply.send(self.state_msg());
            }
            PhoneMsg::Ping => {
                let _ = reply.send(DeskMsg::Pong);
            }
            PhoneMsg::Claim { rid, device_id } => {
                self.request(Op::Claim, device_id, Origin::Phone, Some((reply.clone(), rid)));
            }
            PhoneMsg::Release { rid, device_id } => {
                self.request(Op::Release, device_id, Origin::Phone, Some((reply.clone(), rid)));
            }
            PhoneMsg::SetPreferred { device_id } => self.set_preferred(&device_id),
            PhoneMsg::SetRules { rules } => self.set_rules(rules),
            PhoneMsg::SetVolume { level } => {
                if let Err(e) = crate::volume::set_master(level) {
                    crate::log!("volume: {e}");
                }
                // Other phones see the change on the monitor's next sample;
                // the sender already shows it.
                lock(&self.live).volume = Some(level.clamp(0.0, 1.0));
            }
            PhoneMsg::Mixer => {
                let _ = reply.send(DeskMsg::Mixer { apps: crate::volume::apps() });
            }
            PhoneMsg::SetAppVolume { id, level, muted } => {
                if let Err(e) = crate::volume::set_app(&id, level, muted) {
                    crate::log!("mixer: {e}");
                }
                let _ = reply.send(DeskMsg::Mixer { apps: crate::volume::apps() });
            }
            PhoneMsg::Unpair => self.forget_phone(phone_id),
        }
    }

    // ---- switching -----------------------------------------------------

    /// Starts a connect or release on a worker thread. At most one runs at a time.
    pub fn request(self: &Arc<Self>, op: Op, device_id: Option<String>, origin: Origin, reply: Option<(Sender<DeskMsg>, u32)>) {
        let respond = move |ok: bool, reason: Option<String>| {
            if let Some((tx, rid)) = &reply {
                let _ = tx.send(DeskMsg::Result { rid: *rid, ok, reason });
            }
        };

        let preferred = lock(&self.config).preferred_id.clone();
        let target = {
            let mut live = lock(&self.live);
            if live.busy.is_some() {
                drop(live);
                return respond(false, Some("Hop is already switching. Try again in a moment.".into()));
            }
            let Some(target) = pick_target(&live.devices, preferred.as_deref(), device_id.as_deref()) else {
                drop(live);
                return respond(false, Some("No Bluetooth headphones are paired with this PC.".into()));
            };
            live.busy = Some(op);
            if origin == Origin::Auto && op == Op::Claim {
                live.last_auto_claim = Some(Instant::now());
            }
            target
        };
        self.changed();
        crate::log!("{}: {} ({:?})", op.as_str(), target.name, origin);

        let engine = Arc::clone(self);
        thread::spawn(move || {
            let _com = ComGuard::multithreaded();
            let result = match op {
                Op::Claim => engine.claim(&target),
                Op::Release => engine.release(&target),
            };
            lock(&engine.live).busy = None;
            engine.refresh_devices();
            if let Err(reason) = &result {
                crate::log!("{} failed: {reason}", op.as_str());
                if origin != Origin::Phone {
                    engine.balloon(format!("Couldn't {} {}", if op == Op::Claim { "connect" } else { "release" }, target.name), reason.clone());
                }
            }
            match result {
                Ok(()) => respond(true, None),
                Err(reason) => respond(false, Some(reason)),
            }
            engine.changed();
        });
    }

    fn wait_for(&self, id: &str, connected: bool, timeout: Duration) -> Option<BtAudioDevice> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(d) = bt::devices().ok()?.into_iter().find(|d| d.id == id && d.connected == connected) {
                return Some(d);
            }
            thread::sleep(Duration::from_millis(400));
        }
        None
    }

    fn claim(&self, target: &BtAudioDevice) -> Result<(), String> {
        let make_default = lock(&self.config).rules.make_default;
        let device = if target.connected {
            target.clone()
        } else {
            bt::connect(&target.id)?;
            self.wait_for(&target.id, true, CONNECT_TIMEOUT).ok_or_else(|| {
                format!("{} didn't connect. Make sure they're out of the case and nearby, then try again.", target.name)
            })?
        };
        if make_default && let Some(endpoint) = &device.stereo_endpoint {
            // Give Windows a moment to finish bringing up the stereo endpoint.
            thread::sleep(Duration::from_millis(300));
            if let Err(e) = bt::set_default_output(endpoint) {
                crate::log!("claim: couldn't set default output: {e}");
            }
        }
        lock(&self.live).suppress_auto_claim = false;
        Ok(())
    }

    fn release(&self, target: &BtAudioDevice) -> Result<(), String> {
        {
            let mut live = lock(&self.live);
            live.suppress_auto_claim = live.pc_playing;
        }
        if !target.connected {
            return Ok(());
        }
        bt::disconnect(&target.id)?;
        self.wait_for(&target.id, false, DISCONNECT_TIMEOUT)
            .map(|_| ())
            .ok_or_else(|| format!("Windows is still holding on to {}. Try again.", target.name))
    }

    // ---- automatic rules -----------------------------------------------

    /// Samples PC audio twice a second and applies the rules. Blocks; run on its own thread.
    pub fn run_monitor(self: Arc<Self>) {
        let _com = ComGuard::multithreaded();
        let meter = match Meter::new() {
            Ok(m) => m,
            Err(e) => {
                crate::log!("activity: meter unavailable: {}", e.message());
                return;
            }
        };
        let mut debounce = Debounce::new(PLAYING_AFTER_TICKS, QUIET_AFTER_TICKS);
        let mut tick: u32 = 0;
        lock(&self.live).quiet_since = Some(Instant::now());

        while !self.stopping.load(Ordering::SeqCst) {
            thread::sleep(TICK);
            tick = tick.wrapping_add(1);

            let mut dirty = false;
            if tick.is_multiple_of(DEVICE_REFRESH_TICKS) && lock(&self.live).busy.is_none() {
                dirty |= self.refresh_devices();
            }

            // Volume changed on the PC itself (keyboard keys, Windows flyout)
            // or by the default output switching to another device.
            if let Some(level) = crate::volume::master() {
                let mut live = lock(&self.live);
                if live.volume.is_none_or(|v| (v - level).abs() > 0.005) {
                    live.volume = Some(level);
                    dirty = true;
                }
            }

            let flipped = debounce.feed(meter.peak() > SILENCE);
            if let Some(playing) = flipped {
                let mut live = lock(&self.live);
                live.pc_playing = playing;
                if playing {
                    live.quiet_since = None;
                } else {
                    live.quiet_since = Some(Instant::now());
                    live.suppress_auto_claim = false;
                    live.auto_released_this_quiet = false;
                }
                dirty = true;
            }

            if let Some((op, id)) = self.due_action(flipped == Some(true)) {
                self.request(op, Some(id), Origin::Auto, None);
            } else if dirty {
                self.changed();
            }
        }
    }

    fn due_action(&self, started_playing: bool) -> Option<(Op, String)> {
        let config = lock(&self.config).clone();
        let mut live = lock(&self.live);
        if live.busy.is_some() {
            return None;
        }
        let target = pick_target(&live.devices, config.preferred_id.as_deref(), None)?;
        let rules = config.rules;

        if started_playing
            && rules.auto_claim
            && !target.connected
            && !live.suppress_auto_claim
            && live.last_auto_claim.is_none_or(|t| t.elapsed() > AUTO_CLAIM_COOLDOWN)
        {
            return Some((Op::Claim, target.id));
        }

        let idle = Duration::from_secs(u64::from(rules.idle_minutes) * 60);
        if rules.auto_release
            && target.connected
            && !live.pc_playing
            && !live.auto_released_this_quiet
            && live.quiet_since.is_some_and(|t| t.elapsed() >= idle)
        {
            live.auto_released_this_quiet = true;
            return Some((Op::Release, target.id));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str) -> BtAudioDevice {
        BtAudioDevice { id: id.into(), name: name.into(), kind: bt::kind_for(name), connected: false, stereo_endpoint: None }
    }

    #[test]
    fn target_prefers_request_then_preference_then_airpods() {
        let devices = vec![dev("a", "AirPods Pro"), dev("b", "WH-1000XM5")];
        assert_eq!(pick_target(&devices, None, None).unwrap().id, "a");
        assert_eq!(pick_target(&devices, Some("b"), None).unwrap().id, "b");
        assert_eq!(pick_target(&devices, Some("b"), Some("a")).unwrap().id, "a");
        assert_eq!(pick_target(&devices, Some("gone"), None).unwrap().id, "a");
        assert!(pick_target(&[], None, None).is_none());
    }

    #[test]
    fn codes_are_six_digits() {
        for _ in 0..100 {
            let c = pairing_code();
            assert_eq!(c.len(), 6);
            assert!(c.bytes().all(|b| b.is_ascii_digit()));
        }
        assert_eq!(spaced("123456"), "123 456");
    }
}
