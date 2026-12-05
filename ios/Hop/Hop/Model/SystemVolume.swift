import AVFoundation
import MediaPlayer
import Observation
import SwiftUI

/// The iPhone's own output volume.
///
/// iOS has no public setter for system volume; the supported way to change
/// it from an app is the slider inside `MPVolumeView`. Hop keeps one
/// invisible `MPVolumeView` in the hierarchy (`SystemVolumeHost`) and drives
/// its slider. While that view is on screen, iOS also skips its own volume
/// HUD, so Hop's slider is the only feedback.
@MainActor
@Observable
final class SystemVolume {
    static let shared = SystemVolume()

    private(set) var level: Double

    @ObservationIgnored weak var slider: UISlider?
    @ObservationIgnored private var observation: NSKeyValueObservation?

    private init() {
        let session = AVAudioSession.sharedInstance()
        // Ambient + mix-with-others: activating never interrupts other audio,
        // and an active session is what makes outputVolume observable.
        try? session.setActive(true, options: [])
        level = Double(session.outputVolume)
        observation = session.observe(\.outputVolume, options: [.new]) { session, _ in
            let value = Double(session.outputVolume)
            Task { @MainActor in SystemVolume.shared.level = value }
        }
    }

    func set(_ value: Double) {
        let value = min(max(value, 0), 1)
        level = value
        guard let slider else { return }
        slider.setValue(Float(value), animated: false)
        slider.sendActions(for: .valueChanged)
    }
}

/// The invisible `MPVolumeView` that `SystemVolume` drives.
struct SystemVolumeHost: UIViewRepresentable {
    func makeUIView(context: Context) -> MPVolumeView {
        let view = MPVolumeView(frame: CGRect(x: 0, y: 0, width: 120, height: 30))
        view.alpha = 0.0001
        view.isUserInteractionEnabled = false
        // The slider is created lazily; look it up once the view is in a window.
        DispatchQueue.main.async {
            SystemVolume.shared.slider = view.subviews.compactMap { $0 as? UISlider }.first
        }
        return view
    }

    func updateUIView(_ view: MPVolumeView, context: Context) {
        if SystemVolume.shared.slider == nil {
            SystemVolume.shared.slider = view.subviews.compactMap { $0 as? UISlider }.first
        }
    }
}
