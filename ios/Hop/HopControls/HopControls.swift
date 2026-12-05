import AppIntents
import AVFoundation
import SwiftUI
import WidgetKit

/// Control Center, Lock Screen and Action button controls. iOS lets people
/// resize each control in Control Center's edit mode: the smallest size shows
/// the symbol, larger sizes add the title and value.
@main
struct HopControlsBundle: WidgetBundle {
    var body: some Widget {
        AirPodsControl()
        MoveToPCControl()
        MoveToIPhoneControl()
    }
}

/// One toggle that shows where the AirPods are and moves them on tap.
struct AirPodsControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: HopControlKind.location, provider: LocationProvider()) { onPC in
            ControlWidgetToggle("AirPods", isOn: onPC, action: SetAirPodsOnPCIntent()) { isOn in
                Label(isOn ? "On PC" : "On iPhone", systemImage: isOn ? "pc" : "airpodspro")
            }
            .tint(.blue)
        }
        .displayName("AirPods")
        .description("Shows whether your AirPods are on your iPhone or your PC. Tap to move them.")
    }
}

struct MoveToPCControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: HopControlKind.toPC) {
            ControlWidgetButton(action: MoveToPCIntent()) {
                Label("Move to PC", systemImage: "pc")
            }
        }
        .displayName("Move AirPods to PC")
        .description("Connects your AirPods to your PC.")
    }
}

struct MoveToIPhoneControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: HopControlKind.toIPhone) {
            ControlWidgetButton(action: MoveToIPhoneIntent()) {
                Label("Move to iPhone", systemImage: "iphone")
            }
        }
        .displayName("Move AirPods to iPhone")
        .description("Brings your AirPods back to this iPhone.")
    }
}

/// Decides the toggle's state from this iPhone's own audio route: if a
/// Bluetooth output is in use here, the AirPods are on the iPhone; otherwise
/// they're treated as on the PC. This needs no network access or data shared
/// with the app. The app asks for a refresh whenever the route or the PC's
/// state changes.
struct LocationProvider: ControlValueProvider {
    var previewValue: Bool { false }

    func currentValue() async throws -> Bool {
        let bluetooth: Set<AVAudioSession.Port> = [.bluetoothA2DP, .bluetoothHFP, .bluetoothLE]
        let onIPhone = AVAudioSession.sharedInstance().currentRoute.outputs.contains { bluetooth.contains($0.portType) }
        return !onIPhone
    }
}
