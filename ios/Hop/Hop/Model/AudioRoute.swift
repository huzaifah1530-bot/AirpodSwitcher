import AVFoundation
import Observation
import WidgetKit

/// Watches the iPhone's audio output to tell whether the AirPods are here.
@MainActor
@Observable
final class AudioRouteMonitor {
    /// Names of the Bluetooth outputs currently in use, e.g. "Huzaifah’s AirPods Pro".
    private(set) var bluetoothOutputs: [String] = []
    @ObservationIgnored private var observer: NSObjectProtocol?

    init() {
        // Ambient never interrupts whatever else is playing; Hop itself makes no sound.
        try? AVAudioSession.sharedInstance().setCategory(.ambient, options: [.mixWithOthers])
        refresh()
        observer = NotificationCenter.default.addObserver(
            forName: AVAudioSession.routeChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.refresh()
                // The Control Center toggle reads the route too.
                if #available(iOS 18.0, *) {
                    ControlCenter.shared.reloadControls(ofKind: HopControlKind.location)
                }
            }
        }
    }

    func refresh() {
        let bluetooth: Set<AVAudioSession.Port> = [.bluetoothA2DP, .bluetoothHFP, .bluetoothLE]
        let outputs = AVAudioSession.sharedInstance().currentRoute.outputs
            .filter { bluetooth.contains($0.portType) }
            .map(\.portName)
        if outputs != bluetoothOutputs { bluetoothOutputs = outputs }
    }

    /// Windows and iOS usually report the same Bluetooth name, but quotes and
    /// suffixes differ, so compare loosely.
    func isPlaying(through device: DeviceInfo) -> Bool {
        let target = Self.normalize(device.name)
        return bluetoothOutputs.contains { output in
            let name = Self.normalize(output)
            return name == target || name.contains(target) || target.contains(name)
        }
    }

    private static func normalize(_ name: String) -> String {
        name.lowercased()
            .replacingOccurrences(of: "’", with: "'")
            .replacingOccurrences(of: "‘", with: "'")
            .trimmingCharacters(in: .whitespaces)
    }
}
