import AVFoundation
import MediaPlayer
import Observation
import SwiftUI

/// The iPhone's own output volume.
///
/// iOS has no public setter for system volume; the supported way to change
/// it from an app is the slider inside `MPVolumeView`. Hop keeps one
/// invisible `MPVolumeView` in the hierarchy (`SystemVolumeHost`) and drives
/// its slider. While that view is on screen, iOS also skips its own volume HUD.
@MainActor
@Observable
final class SystemVolume {
    static let shared = SystemVolume()

    private(set) var level: Double

    @ObservationIgnored weak var host: MPVolumeView?
    @ObservationIgnored private var observation: NSKeyValueObservation?

    private init() {
        let session = AVAudioSession.sharedInstance()
        // An active session is what makes outputVolume report and observe.
        // The app's category is ambient + mix-with-others, so this never
        // interrupts other audio.
        try? session.setActive(true, options: [])
        level = Double(session.outputVolume)
        observation = session.observe(\.outputVolume, options: [.new]) { session, _ in
            let value = Double(session.outputVolume)
            Task { @MainActor in SystemVolume.shared.level = value }
        }
    }

    /// Re-reads the volume (e.g. after returning to the foreground).
    func refresh() {
        try? AVAudioSession.sharedInstance().setActive(true, options: [])
        level = Double(AVAudioSession.sharedInstance().outputVolume)
    }

    func set(_ value: Double) {
        let value = min(max(value, 0), 1)
        level = value
        // MPVolumeView builds its slider lazily, so find it at use time.
        guard let slider = host.flatMap(Self.findSlider) else { return }
        slider.setValue(Float(value), animated: false)
        slider.sendActions(for: .valueChanged)
    }

    private static func findSlider(in view: UIView) -> UISlider? {
        for sub in view.subviews {
            if let slider = sub as? UISlider { return slider }
            if let slider = findSlider(in: sub) { return slider }
        }
        return nil
    }
}

/// The invisible `MPVolumeView` that `SystemVolume` drives. It has to stay
/// in a window and not be `isHidden`, or iOS ignores its slider.
struct SystemVolumeHost: UIViewRepresentable {
    func makeUIView(context: Context) -> MPVolumeView {
        let view = MPVolumeView(frame: CGRect(x: -400, y: -400, width: 120, height: 30))
        view.alpha = 0.01
        SystemVolume.shared.host = view
        return view
    }

    func updateUIView(_ view: MPVolumeView, context: Context) {
        SystemVolume.shared.host = view
    }
}
