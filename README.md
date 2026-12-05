# Hop

Move your AirPods between your iPhone and your Windows PC with one tap.

- **Hop for iPhone** is a native SwiftUI app. It shows where your AirPods are, and you tap a device to move them there. It also adds Siri, Shortcuts and Action-button actions.
- **Hop for Windows** is a ~1 MB app that lives in the system tray. It listens on your Wi-Fi for the phone and does the actual Bluetooth switching. It can also move the AirPods to the PC by itself when the PC starts playing audio. Its window (Mica, Fluent design) is where you pair iPhones, see where the AirPods are, and set the automatic switching rules.

## How it works

iOS has no public API that lets an app connect Bluetooth headphones. Windows does: the same driver call its own "Connect" button uses (`KSPROPERTY_ONESHOT_RECONNECT`). So the PC does the Bluetooth work for both directions:

| You choose | What happens |
|---|---|
| **PC** | The listener connects the AirPods. They leave the iPhone and Windows makes them the default output. |
| **iPhone** | The listener disconnects them from the PC, and the iPhone normally picks them up within a second or two. If it doesn't, Hop opens the system audio picker so one tap finishes the move. |

Everything stays on your local network and is end-to-end encrypted. There's no account and no server. See [docs/protocol.md](docs/protocol.md) for the details.

## Install

The builds come from GitHub Actions: open the **Actions** tab, pick the latest green run, and download its artifact. Once releases are published, they'll be on the [Releases](../../releases) page.

**Windows: installer** (`Hop-Setup-*.zip`)
1. Unzip it and run `Hop-Setup-*.exe`. It installs for your user only (no admin prompt) into `%LOCALAPPDATA%\Programs\Hop`, adds Hop to the Start menu, and registers an uninstaller under **Settings › Apps**.
2. Hop opens and asks once to let your iPhone through Windows Firewall. Choose **Allow**, then **Yes**.
3. Your Wi-Fi network must be set to **Private** in Windows settings. Hop warns you if it isn't.
4. Hop starts with Windows from then on, in the tray. Turn that off in **Settings** in the Hop window. To update, run a newer installer.

**Windows: portable** (`Hop-Portable-*.zip`)
- Extract the zip anywhere (a USB stick works) and run `HopPortable.exe`. Nothing is installed. Its data lives in a `HopData` folder next to it, and it doesn't start with Windows unless you turn that on.

Windows 10 needs the Microsoft Edge WebView2 Runtime for Hop's window. Windows 11 already has it.

**iPhone** (`Hop-*.ipa`)
1. Sideload it with AltStore, SideStore or Sideloadly.
2. Open Hop, choose your PC, and enter the 6-digit code the PC shows.

Your AirPods need to be paired with both the iPhone and the PC in the normal way first.

## The Windows app

- **Window** (click the tray icon): where the AirPods are, a one-click connect or release, paired iPhones, and the automatic switching rules. Pairing codes appear in a popup. Firewall and network problems show up as alerts with a fix button.
- **Tray menu** (right-click): open Hop, connect or release, pairing code, settings, quit.
- Closing the window keeps Hop running in the tray. Use **Quit Hop** to exit.
- The log lives in `%APPDATA%\Hop` (Settings › Open log folder). Check it if a switch fails.

## Diagnostics

`Hop.exe` also has a few command-line verbs:

```
Hop --list                 # paired Bluetooth audio devices and their state
Hop --connect AirPods      # connect by (part of) the name
Hop --disconnect AirPods
Hop --meter                # what the audio-activity detector sees
Hop --mixer                # per-app volume levels
Hop --firewall             # whether the iPhone can get through the firewall
```

## Building

There are four workflows in `.github/workflows`:

| Workflow | Runs on | Output |
|---|---|---|
| `ios-build.yml` | `macos-26`, XcodeGen + `xcodebuild` | Unsigned `.ipa` artifact |
| `desktop-build.yml` | `windows-latest`, clippy + tests + release build + Inno Setup | `Hop-Setup-*.zip` (installer inside) and `Hop-Portable-*.zip` artifacts |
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
  src/tray.rs       tray icon, menu, UI-thread message loop
  src/window.rs     management window (WebView2 + Mica)
  src/ui/           the window's HTML, CSS and JS
  src/install.rs    installed / portable modes, single instance
  installer/        Inno Setup script and portable readme
  res/              icon, manifest, version resource
  interop/          crypto test vectors + Swift checker
ios/Hop/            iPhone app (SwiftUI, XcodeGen)
docs/protocol.md    wire protocol
tools/make-icon.ps1 renders the app icon
```
