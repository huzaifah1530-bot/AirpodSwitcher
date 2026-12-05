//! Plays the iPhone's side of the link against a running debug listener.
//!
//!   cargo run --example phone_sim -- 127.0.0.1:47863 pair     # first pairing
//!   cargo run --example phone_sim -- 127.0.0.1:47863          # reconnect, print state
//!   cargo run --example phone_sim -- 127.0.0.1:47863 claim    # or release
//!
//! Pairing reads the code from the debug build's log, so it only works with
//! a `cargo run` (debug) listener on the same machine.

#[cfg(windows)]
fn main() {
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    use hop::link::crypto::{self, KeyPair, Opener, Sealer, random};
    use hop::link::proto::{DeskMsg, Handshake, PhoneMsg};
    use hop::link::{b64, read_frame, unb64, write_frame};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let addr = args.first().cloned().unwrap_or_else(|| "127.0.0.1:47863".into());
    let verb = args.get(1).map(String::as_str).unwrap_or("status");

    // Persist the simulated phone's identity between runs.
    let state_path = hop::util::data_dir().join("phone_sim.json");
    let (device_id, phone, mut desk_pub) = match std::fs::read_to_string(&state_path).ok().and_then(|s| {
        let v: serde_json::Value = serde_json::from_str(&s).ok()?;
        Some((v["id"].as_str()?.to_string(), unb64::<32>(v["secret"].as_str()?)?, unb64::<32>(v["desk"].as_str()?)?))
    }) {
        Some((id, secret, desk)) if verb != "pair" => (id, KeyPair::from_secret(secret), Some(desk)),
        _ => (hop::store::new_id(), KeyPair::generate(), None),
    };

    let mut s = TcpStream::connect(&addr).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let send = |s: &mut TcpStream, m: &Handshake| write_frame(s, &serde_json::to_vec(m).unwrap()).unwrap();
    let recv = |s: &mut TcpStream| -> Handshake { serde_json::from_slice(&read_frame(s).unwrap()).unwrap() };

    let mut code = None;
    if verb == "pair" {
        send(&mut s, &Handshake::PairRequest { name: "Simulated iPhone".into() });
        let Handshake::PairShown { public, name, .. } = recv(&mut s) else { panic!("expected pair-shown") };
        println!("pairing with {name}");
        desk_pub = unb64::<32>(&public);
        let log = hop::util::data_dir().join("hop.log");
        let deadline = Instant::now() + Duration::from_secs(5);
        while code.is_none() && Instant::now() < deadline {
            code = std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .rev()
                .find_map(|l| l.split("pairing: debug code ").nth(1).map(str::to_string));
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("code from log: {code:?}");
    }
    let desk_pub = desk_pub.expect("no desk key; run with `pair` first");

    let eph = KeyPair::generate();
    let nonce = random::<16>();
    let proof = code.as_deref().map(|c| b64(&crypto::phone_proof(c, &phone.public(), &eph.public(), &nonce, &desk_pub)));
    send(
        &mut s,
        &Handshake::Hello {
            v: 1,
            device_id: device_id.clone(),
            name: "Simulated iPhone".into(),
            public: b64(&phone.public()),
            eph: b64(&eph.public()),
            nonce: b64(&nonce),
            proof,
        },
    );
    let (desk_eph, desk_nonce, confirm) = match recv(&mut s) {
        Handshake::HelloOk { eph, nonce, confirm, .. } => (unb64::<32>(&eph).unwrap(), unb64::<16>(&nonce).unwrap(), confirm),
        other => {
            println!("rejected: {other:?}");
            std::process::exit(1);
        }
    };
    if let Some(c) = &code {
        let expected = b64(&crypto::desk_confirm(c, &desk_pub, &desk_eph, &desk_nonce, &phone.public()));
        assert_eq!(confirm.as_deref(), Some(expected.as_str()), "desk confirm mismatch");
        println!("desk confirmed the code");
        let saved = serde_json::json!({ "id": device_id, "secret": b64(&phone.secret_bytes()), "desk": b64(&desk_pub) });
        std::fs::write(&state_path, saved.to_string()).unwrap();
    }

    let keys = crypto::derive_session(&phone.agree(&desk_pub), &eph.agree(&desk_eph), &nonce, &desk_nonce);
    let mut sealer = Sealer::new(&keys.phone_to_desk);
    let mut opener = Opener::new(&keys.desk_to_phone);
    let mut next = |s: &mut TcpStream| -> DeskMsg {
        let plain = opener.open(&read_frame(s).unwrap()).expect("desk frame failed to authenticate");
        serde_json::from_slice(&plain).unwrap()
    };
    println!("state: {:?}", next(&mut s));

    let level = args.get(2).and_then(|v| v.parse::<f32>().ok());
    let msg = match verb {
        "claim" => PhoneMsg::Claim { rid: 1, device_id: None },
        "release" => PhoneMsg::Release { rid: 1, device_id: None },
        "mixer" => PhoneMsg::Mixer,
        // Sets the volume, then pings so the loop below has something to wait for.
        "volume" => PhoneMsg::SetVolume { level: level.expect("volume needs a level, e.g. volume 0.4") },
        _ => PhoneMsg::Ping,
    };
    let send = |sealer: &mut Sealer, s: &mut TcpStream, m: &PhoneMsg| {
        write_frame(s, &sealer.seal(&serde_json::to_vec(m).unwrap())).unwrap();
    };
    send(&mut sealer, &mut s, &msg);
    if verb == "volume" {
        send(&mut sealer, &mut s, &PhoneMsg::Ping);
    }
    loop {
        let m = next(&mut s);
        match &m {
            DeskMsg::Mixer { apps } => {
                for a in apps {
                    println!("   {:<8} {:<32} {:>4.0}%{}", a.id, a.name, a.level * 100.0, if a.muted { " muted" } else { "" });
                }
            }
            _ => println!("<- {m:?}"),
        }
        if matches!(m, DeskMsg::Pong | DeskMsg::Result { .. } | DeskMsg::Mixer { .. }) {
            break;
        }
    }
}

#[cfg(not(windows))]
fn main() {}
