# Hop

Move your AirPods between your iPhone and your Windows PC with one tap.

- **Hop for iPhone** is a native SwiftUI app. It shows where your AirPods are, and you tap a device to move them there. It also adds Siri, Shortcuts and Action-button actions.
- **Hop for Windows** is a single ~1 MB tray app with no window. It listens on your Wi-Fi for the phone and does the actual Bluetooth switching. It can also move the AirPods to the PC by itself when the PC starts playing audio.

## How it works

iOS has no public API that lets an app connect Bluetooth headphones. Windows does: the same driver call its own "Connect" button uses (`KSPROPERTY_ONESHOT_RECONNECT`). So the PC does the Bluetooth work for both directions:

| You choose | What happens |
|---|---|
| **PC** | The listener connects the AirPods. They leave the iPhone and Windows makes them the default output. |
| **iPhone** | The listener disconnects them from the PC, and the iPhone normally picks them up within a second or two. If it doesn't, Hop opens the system audio picker so one tap finishes the move. |

Everything stays on your local network and is end-to-end encrypted. There's no account and no server. See [docs/protocol.md](docs/protocol.md) for the details.

## Install

The builds come from GitHub Actions: open the **Actions** tab, pick the latest green run, and download its artifact. Once releases are published, they'll be on the [Releases](../../releases) page.

**Windows** (`Hop-Windows-*.zip`)
1. Run `hop-listener.exe`. You can open it straight from the zip: it copies itself to `%LOCALAPPDATA%\Programs\Hop` and restarts from there. A headphones icon appears in the system tray.
2. Hop asks once to allow your iPhone through Windows Firewall. Choose **OK**, then **Yes**. If you skip it, use **Allow iPhone through Windows Firewall…** in the tray menu later.
3. Your Wi-Fi network must be set to **Private** in Windows settings. On a Public network, the iPhone can't connect.
4. Hop starts with Windows from then on. You can turn that off in the tray menu. Running a newer copy replaces the old one.

**iPhone** (`Hop-*.ipa`)
1. Sideload it with AltStore, SideStore or Sideloadly.
2. Open Hop, choose your PC, and enter the 6-digit code the PC shows.

Your AirPods need to be paired with both the iPhone and the PC in the normal way first.

## Tray menu

- Connect or release the AirPods.
- Pick which headphones Hop controls (if you have more than one pair).
- Show a pairing code, or forget a paired iPhone.
- Automatic switching options and Start with Windows.
- Open log folder (`%APPDATA%\Hop`). Check the log there if a switch fails.

## Diagnostics

`hop-listener.exe` also has a few command-line verbs:

```
hop-listener --list                 # paired Bluetooth audio devices and their state
hop-listener --connect AirPods      # connect by (part of) the name
hop-listener --disconnect AirPods
hop-listener --meter                # what the audio-activity detector sees
```

## Building

There are four workflows in `.github/workflows`:

| Workflow | Runs on | Output |
|---|---|---|
| `ios-build.yml` | `macos-26`, XcodeGen + `xcodebuild` | Unsigned `.ipa` artifact |
| `desktop-build.yml` | `windows-latest`, clippy + tests + release build | `Hop-Windows-*.zip` artifact |
| `link-interop.yml` | `macos-26` | Checks the Swift crypto against the Rust test vectors |
| `release.yml` | Manual only | Publishes a GitHub Release with both builds |

To build the listener locally on Windows (it needs the MSVC Build Tools):

```
cd desktop
cargo test
cargo build --release
```

The iOS project is generated from `ios/Hop/project.yml` with `xcodegen generate`, so a Mac is needed to build it locally. CI does this for you.

## Repo layout

```
desktop/            Windows listener (Rust)
  src/link/         protocol, framing, crypto (platform-neutral)
  src/bt.rs         Bluetooth connect/disconnect, default output
  src/activity.rs   PC audio activity
  src/engine.rs     state, rules, pairing
  src/server.rs     TCP server, handshake, mDNS upkeep
  src/tray.rs       tray icon and menu
  interop/          crypto test vectors + Swift checker
ios/Hop/            iPhone app (SwiftUI, XcodeGen)
docs/protocol.md    wire protocol
tools/make-icon.ps1 renders the app icon
```
