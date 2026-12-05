# Hop link protocol (v1)

How the iPhone app and the Windows listener talk. Implemented in
`desktop/src/link/` (Rust) and `ios/Hop/Hop/Link/` (Swift).
`desktop/interop/kat.json` holds known-answer vectors that both sides are tested against.

## Discovery

The listener advertises `_hop._tcp` over mDNS using Windows' built-in responder (`DnsServiceRegister`).

| TXT key | Value |
|---|---|
| `id` | Desk id (UUID, stable per Windows user) |
| `n` | PC name |
| `v` | Protocol version (`1`) |
| `h` | Primary IPv4 address |
| `p` | TCP port |

The default port is 47863; if it's taken, the listener picks a random one.
The phone saves `h`/`p` so it can still connect on networks that block multicast.

## Framing

TCP. Each frame is a `u32` big-endian length followed by the payload, which is capped at 64 KiB.
Handshake payloads are UTF-8 JSON. After the handshake, every payload is encrypted.

## Keys

- Each side has a long-lived X25519 identity key:
  - Phone: stored in the iOS Keychain.
  - PC: stored in `%APPDATA%\Hop\identity.dat`, protected with DPAPI.
- Each connection adds an ephemeral X25519 key and a 16-byte nonce from each side.

```
static    = X25519(phoneStatic, deskStatic)
ephemeral = X25519(phoneEph, deskEph)
okm       = HKDF-SHA256(ikm = static ‖ ephemeral,
                        salt = phoneNonce ‖ deskNonce,
                        info = "hop-link-v1", L = 64)
phone→desk key = okm[0..32]     desk→phone key = okm[32..64]
```

Frames use ChaCha20-Poly1305 with no AAD:
- The nonce is 4 zero bytes followed by a `u64` big-endian counter.
- Each direction has its own counter, starting at 0.
- A frame is `ciphertext ‖ tag`.
- A frame that fails to open ends the connection, which also catches replays and reordering.

## Pairing

1. Phone → `{"t":"pair-request","name":"…"}`
2. The PC shows a 6-digit code (in a notification and its tray menu, valid for 3 minutes) and replies
   `{"t":"pair-shown","deskId":"…","name":"…","pub":"<desk identity, base64>"}`.
3. The user types the code. The phone sends `hello` (below) with
   `proof = HMAC-SHA256(code, "hop-pair-phone-v1" ‖ phonePub ‖ phoneEph ‖ phoneNonce ‖ deskPub)`.
4. The PC checks the proof (5 wrong attempts cancel the code), then replies with `hello-ok` including
   `confirm = HMAC-SHA256(code, "hop-pair-desk-v1" ‖ deskPub ‖ deskEph ‖ deskNonce ‖ phonePub)`.
   The phone checks `confirm` before trusting the desk key it received in step 2.

Both sides then pin each other's identity key.
A six-digit code would not stop an attacker who is actively on the network during those three minutes.
That trade-off is accepted because the worst that attacker can do is toggle your AirPods.

## Handshake

```
phone → {"t":"hello","v":1,"deviceId","name","pub","eph","nonce","proof"?}
desk  → {"t":"hello-ok","deskId","name","eph","nonce","confirm"?}
      | {"t":"error","code":"version|malformed|unpaired|no-pairing|bad-code"}
```

The desk's first encrypted frame is always `state`. When reconnecting without a code, the phone authenticates the desk by being able to open that frame, because the keys depend on the desk's pinned static key.

## Volume

- `state.volume` is the PC's master volume (0–1). The listener re-reads it twice a second and pushes `state` when it changes.
- `set-volume {level}` sets it.
- `mixer` asks for `{"t":"mixer","apps":[{id,name,level,muted}]}`. `id` is a process id, or `system` for System Sounds. The phone polls this once a second while its mixer is open.
- `set-app-volume {id, level?, muted?}` changes every audio session of that app, then replies with `mixer`.

## Session messages (encrypted JSON)

Phone → PC:

| `t` | Fields | Effect |
|---|---|---|
| `status` | | Reply with `state` |
| `claim` | `rid`, `deviceId?` | Connect the AirPods to the PC |
| `release` | `rid`, `deviceId?` | Disconnect them from the PC |
| `set-preferred` | `deviceId` | Choose which headphones Hop controls |
| `set-rules` | `rules` | Update automatic switching |
| `unpair` | | The PC forgets this phone |
| `ping` | | Reply `pong`. The phone sends one every 20 s; the PC drops idle connections after 65 s |

PC → phone:

- `state`: `{deskName, devices:[{id,name,kind,onPc}], preferredId?, pcPlaying, rules, busy?, appVersion}`. This is pushed whenever anything changes.
- `result`: `{rid, ok, reason?}`, the answer to a `claim` or `release`.
- `pong`.

`rules` is `{autoClaim, autoRelease, idleMinutes, makeDefault}`.

## Automatic switching (PC side)

- PC audio counts as "playing" after 2 s of sound above silence, read from the WASAPI session peak meters. The system-sounds session is ignored. It counts as "quiet" after 3 s of silence.
- **autoClaim:** on a quiet→playing transition, if the AirPods aren't on the PC, connect them. Attempts are at least 20 s apart.
- A `release` while the PC is playing sets a suppression flag. The next quiet period clears it, so ongoing audio can't immediately pull the AirPods back.
- **autoRelease:** once the PC has been quiet for `idleMinutes`, release the AirPods. This happens once per quiet period.
