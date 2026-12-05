//! LAN listener: TCP server, handshake, encrypted session, mDNS upkeep.
//! Protocol details live in `docs/protocol.md`.

use std::io::ErrorKind;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::engine::Engine;
use crate::link::crypto::{self, KeyPair, Opener, Sealer, random};
use crate::link::proto::{DEFAULT_PORT, DeskMsg, Handshake, LINK_VERSION, PhoneMsg, error_code};
use crate::link::{b64, read_frame, unb64, write_frame};
use crate::mdns;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Long enough for someone to read the code off the PC and type it.
const PAIRING_TIMEOUT: Duration = Duration::from_secs(180);
/// The phone pings every 20 s while it's in the foreground.
const IDLE_TIMEOUT: Duration = Duration::from_secs(65);

static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_started() -> bool {
    STARTED.load(std::sync::atomic::Ordering::SeqCst)
}

/// Starts the server once; later calls do nothing. Errors are reported as a notice.
pub fn ensure_started(engine: &Arc<Engine>) {
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Err(e) = start(Arc::clone(engine)) {
        crate::log!("server failed to start: {e}");
        STARTED.store(false, std::sync::atomic::Ordering::SeqCst);
        engine.notice("Hop can't listen on the network", e.to_string());
    }
}

/// Binds the listener and starts the accept and mDNS threads. Returns the port.
fn start(engine: Arc<Engine>) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("0.0.0.0", DEFAULT_PORT)).or_else(|e| {
        crate::log!("server: port {DEFAULT_PORT} unavailable ({e}), using a random port");
        TcpListener::bind(("0.0.0.0", 0))
    })?;
    let port = listener.local_addr()?.port();
    crate::log!("server: listening on {port}");
    engine.set_port(port);

    let accept_engine = Arc::clone(&engine);
    thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let engine = Arc::clone(&accept_engine);
                    thread::spawn(move || {
                        let peer = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
                        if let Err(e) = serve(&engine, stream)
                            && !matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::TimedOut | ErrorKind::WouldBlock)
                        {
                            crate::log!("server: {peer}: {e}");
                        }
                    });
                }
                Err(e) => crate::log!("server: accept failed: {e}"),
            }
        }
    });

    thread::spawn(move || keep_advertising(&engine, port));
    Ok(port)
}

/// Re-registers the Bonjour record whenever the PC's address changes
/// (Wi-Fi roaming, VPN, sleep/wake).
fn keep_advertising(engine: &Engine, port: u16) {
    let mut current: Option<mdns::Advertisement> = None;
    loop {
        let ip = crate::util::primary_ipv4();
        if ip != current.as_ref().map(|a| a.ip) {
            current = None;
            if let Some(ip) = ip {
                let info = mdns::ServiceInfo { desk_id: &engine.desk_id, name: &engine.desk_name, port, ip };
                match mdns::advertise(&info) {
                    Ok(ad) => current = Some(ad),
                    Err(e) => crate::log!("mdns: {e}"),
                }
            }
        }
        thread::sleep(Duration::from_secs(15));
    }
}

fn send_plain(stream: &mut TcpStream, msg: &Handshake) -> std::io::Result<()> {
    write_frame(stream, &serde_json::to_vec(msg).expect("handshake serializes"))
}

fn reject(stream: &mut TcpStream, code: &str) -> std::io::Result<()> {
    let _ = send_plain(stream, &Handshake::Error { code: code.into() });
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
}

struct HelloData {
    device_id: String,
    name: String,
    public_b64: String,
    public: [u8; 32],
    eph: [u8; 32],
    nonce: [u8; 16],
    proof: Option<Vec<u8>>,
}

fn serve(engine: &Arc<Engine>, mut stream: TcpStream) -> std::io::Result<()> {
    // Volume and mixer requests are handled on this thread and use COM.
    let _com = crate::util::ComGuard::multithreaded();
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;

    // 1. Optional pair request, then hello.
    let hello = loop {
        let frame = read_frame(&mut stream)?;
        match serde_json::from_slice::<Handshake>(&frame) {
            Ok(Handshake::PairRequest { name }) => {
                engine.begin_pairing(Some(&name));
                send_plain(
                    &mut stream,
                    &Handshake::PairShown {
                        desk_id: engine.desk_id.clone(),
                        name: engine.desk_name.clone(),
                        public: b64(&engine.key().public()),
                    },
                )?;
                stream.set_read_timeout(Some(PAIRING_TIMEOUT))?;
            }
            Ok(Handshake::Hello { v, device_id, name, public, eph, nonce, proof }) => {
                if v != LINK_VERSION {
                    return reject(&mut stream, error_code::VERSION);
                }
                let decoded = (unb64::<32>(&public), unb64::<32>(&eph), unb64::<16>(&nonce));
                let (Some(public_key), Some(eph), Some(nonce)) = decoded else {
                    return reject(&mut stream, error_code::MALFORMED);
                };
                use base64::Engine as _;
                let proof = proof.and_then(|p| base64::engine::general_purpose::STANDARD.decode(p).ok());
                let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
                break HelloData { device_id, name, public_b64: public, public: public_key, eph, nonce, proof };
            }
            _ => return reject(&mut stream, error_code::MALFORMED),
        }
    };

    // 2. Known phone, or a valid first-pairing proof.
    let desk_pub = engine.key().public();
    let known = engine.phone(&hello.device_id).is_some_and(|p| p.public == hello.public_b64);
    let pairing_code = if known {
        None
    } else {
        let Some(proof) = &hello.proof else {
            return reject(&mut stream, error_code::UNPAIRED);
        };
        let Some(code) = engine.active_code() else {
            return reject(&mut stream, error_code::NO_PAIRING);
        };
        if !crypto::verify_phone_proof(&code, &hello.public, &hello.eph, &hello.nonce, &desk_pub, proof) {
            engine.pairing_failed();
            return reject(&mut stream, error_code::BAD_CODE);
        }
        Some(code)
    };

    // 3. Session keys.
    let desk_eph = KeyPair::generate();
    let desk_nonce = random::<16>();
    let keys = crypto::derive_session(
        &engine.key().agree(&hello.public),
        &desk_eph.agree(&hello.eph),
        &hello.nonce,
        &desk_nonce,
    );
    let confirm = pairing_code
        .as_deref()
        .map(|code| b64(&crypto::desk_confirm(code, &desk_pub, &desk_eph.public(), &desk_nonce, &hello.public)));
    send_plain(
        &mut stream,
        &Handshake::HelloOk {
            desk_id: engine.desk_id.clone(),
            name: engine.desk_name.clone(),
            eph: b64(&desk_eph.public()),
            nonce: b64(&desk_nonce),
            confirm,
        },
    )?;
    if pairing_code.is_some() {
        engine.complete_pairing(&hello.device_id, &hello.name, &hello.public_b64);
    }

    // 4. Encrypted session. A writer thread owns the send direction so state
    //    pushes from other threads never interleave with replies.
    let (tx, rx) = mpsc::channel::<DeskMsg>();
    let mut writer = stream.try_clone()?;
    let mut sealer = Sealer::new(&keys.desk_to_phone);
    let writer_thread = thread::spawn(move || {
        for msg in rx {
            let json = serde_json::to_vec(&msg).expect("desk message serializes");
            if write_frame(&mut writer, &sealer.seal(&json)).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(Shutdown::Both);
    });

    let _ = tx.send(engine.state_msg());
    let client = engine.register_client(&hello.device_id, tx.clone());
    stream.set_read_timeout(Some(IDLE_TIMEOUT))?;
    let mut opener = Opener::new(&keys.phone_to_desk);
    let result = (|| -> std::io::Result<()> {
        loop {
            let frame = read_frame(&mut stream)?;
            let Some(plain) = opener.open(&frame) else {
                return Err(std::io::Error::new(ErrorKind::InvalidData, "frame failed authentication"));
            };
            match serde_json::from_slice::<PhoneMsg>(&plain) {
                Ok(PhoneMsg::Unpair) => {
                    engine.forget_phone(&hello.device_id);
                    return Ok(());
                }
                Ok(msg) => engine.handle_phone(msg, &tx, &hello.device_id),
                // Newer phones may send messages this build doesn't know; ignore them.
                Err(_) => {}
            }
        }
    })();

    engine.unregister_client(client);
    drop(tx);
    let _ = stream.shutdown(Shutdown::Both);
    let _ = writer_thread.join();
    result
}
