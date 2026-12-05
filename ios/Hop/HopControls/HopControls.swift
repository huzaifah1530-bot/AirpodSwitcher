import AppIntents
import AVFoundation
import SwiftUI
import WidgetKit

/// Control Center, Lock Screen and Action button controls.
///
/// All three are toggles so the one matching where the AirPods are is lit
/// (Control Center draws a toggle's "on" state as a filled, bright tile).
/// People choose each control's size in Control Center's edit mode; larger
/// sizes add the title and the status line.
@main
struct HopControlsBundle: WidgetBundle {
    var body: some Widget {
        AirPodsControl()
        MoveToPCControl()
        MoveToIPhoneControl()
    }
}

/// The all-in-one control: shows where the AirPods are and flips them on tap.
struct AirPodsControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: HopControlKind.location, provider: LocationProvider()) { onPC in
            ControlWidgetToggle("AirPods", isOn: onPC, action: SetAirPodsOnPCIntent()) { isOn in
                Label(isOn ? "On PC · Tap for iPhone" : "On iPhone · Tap for PC", systemImage: isOn ? "pc" : "iphone")
            }
        }
        .displayName("AirPods")
        .description("Shows whether your AirPods are on your iPhone or your PC. Tap to move them to the other one.")
    }
}

/// Lit while the AirPods are on the PC. Tap it when it's dark to move them there.
struct MoveToPCControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: HopControlKind.toPC, provider: LocationProvider()) { onPC in
            ControlWidgetToggle("PC", isOn: onPC, action: SelectPCIntent()) { isOn in
                Label(isOn ? "Connected" : "Move here", systemImage: "pc")
            }
        }
        .displayName("AirPods on PC")
        .description("Lit while your AirPods are on your PC. Tap to move them there.")
    }
}

/// Lit while the AirPods are on this iPhone. Tap it when it's dark to bring them back.
struct MoveToIPhoneControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: HopControlKind.toIPhone, provider: LocationProvider()) { onPC in
            ControlWidgetToggle("iPhone", isOn: !onPC, action: SelectIPhoneIntent()) { isOn in
                Label(isOn ? "Connected" : "Move here", systemImage: "iphone")
            }
        }
        .displayName("AirPods on iPhone")
        .description("Lit while your AirPods are on this iPhone. Tap to bring them back.")
    }
}

/// Where the AirPods are, from this iPhone's own audio route: a Bluetooth
/// output in use here means they're on the iPhone, otherwise they're treated
/// as on the PC. Needs no network access or data shared with the app; the
/// app asks for a reload whenever the route or the PC's state changes.
struct LocationProvider: ControlValueProvider {
    var previewValue: Bool { false }

    func currentValue() async throws -> Bool {
        let bluetooth: Set<AVAudioSession.Port> = [.bluetoothA2DP, .bluetoothHFP, .bluetoothLE]
        let onIPhone = AVAudioSession.sharedInstance().currentRoute.outputs.contains { bluetooth.contains($0.portType) }
        return !onIPhone
    }
}
