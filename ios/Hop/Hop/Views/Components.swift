import AVKit
import SwiftUI

/// Presses in slightly, like system tiles.
struct PressableStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.96 : 1)
            .animation(.spring(response: 0.25, dampingFraction: 0.7), value: configuration.isPressed)
    }
}

/// Horizontal shake for a rejected code. `attempts` drives it.
struct Shake: GeometryEffect {
    var attempts: CGFloat

    var animatableData: CGFloat {
        get { attempts }
        set { attempts = newValue }
    }

    func effectValue(size: CGSize) -> ProjectionTransform {
        ProjectionTransform(CGAffineTransform(translationX: 9 * sin(attempts * .pi * 4), y: 0))
    }
}

/// The system audio route picker, kept invisible in the hierarchy so it can
/// be opened programmatically: when the PC releases the AirPods and iOS
/// doesn't pick them up by itself, one tap in this sheet finishes the move.
struct RoutePickerPresenter: UIViewRepresentable {
    let trigger: Int

    final class Coordinator {
        var lastTrigger: Int
        init(_ trigger: Int) { lastTrigger = trigger }
    }

    func makeCoordinator() -> Coordinator { Coordinator(trigger) }

    func makeUIView(context: Context) -> AVRoutePickerView {
        let picker = AVRoutePickerView(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
        picker.alpha = 0.02
        picker.isUserInteractionEnabled = false
        return picker
    }

    func updateUIView(_ picker: AVRoutePickerView, context: Context) {
        guard trigger != context.coordinator.lastTrigger else { return }
        context.coordinator.lastTrigger = trigger
        DispatchQueue.main.async {
            picker.subviews.compactMap { $0 as? UIButton }.first?.sendActions(for: .touchUpInside)
        }
    }
}
