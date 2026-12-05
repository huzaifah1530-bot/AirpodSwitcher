import SwiftUI

/// A volume row built on the system `Slider`, so it gets the native look
/// (Liquid Glass on iOS 26, the classic slider before that).
///
/// When the level changes from outside (keys on the PC, the iPhone's volume
/// buttons), the thumb glides to the new position instead of jumping. The
/// system slider doesn't animate value changes itself, so the glide is
/// interpolated frame by frame.
struct VolumeSlider: View {
    let value: Double
    let onChange: (_ value: Double, _ final: Bool) -> Void

    /// The finger's position while dragging.
    @State private var dragging: Double?
    /// The in-between position during a glide.
    @State private var gliding: Double?
    @State private var glide: Task<Void, Never>?

    private static let glideDuration: Double = 0.38

    var body: some View {
        Slider(
            value: Binding(
                get: { dragging ?? gliding ?? value },
                set: { newValue in
                    stopGlide()
                    dragging = newValue
                    onChange(newValue, false)
                }
            ),
            in: 0...1,
            onEditingChanged: { editing in
                if editing {
                    stopGlide()
                } else {
                    onChange(dragging ?? value, true)
                    dragging = nil
                }
            }
        )
        .tint(.accentColor)
        .accessibilityLabel("Volume")
        .onChange(of: value) { old, new in
            // The user's own drag already shows where the thumb is.
            guard dragging == nil else { return }
            startGlide(from: gliding ?? old, to: new)
        }
        .onDisappear { stopGlide() }
    }

    private func startGlide(from start: Double, to end: Double) {
        glide?.cancel()
        guard abs(end - start) > 0.004 else {
            gliding = nil
            return
        }
        gliding = start
        glide = Task { @MainActor in
            let began = Date()
            while !Task.isCancelled {
                let t = min(Date().timeIntervalSince(began) / Self.glideDuration, 1)
                // Ease-out quint: quick to respond, soft landing.
                let eased = 1 - pow(1 - t, 5)
                gliding = start + (end - start) * eased
                if t >= 1 { break }
                try? await Task.sleep(for: .milliseconds(8))
            }
            if !Task.isCancelled { gliding = nil }
        }
    }

    private func stopGlide() {
        glide?.cancel()
        glide = nil
        gliding = nil
    }
}

/// The slider under the device tiles plus the Volume Mixer button. Controls
/// the iPhone's volume unless the AirPods are on the PC.
struct VolumeSection: View {
    @Environment(HopModel.self) private var model
    @State private var system = SystemVolume.shared
    @State private var showingMixer = false

    private var onPC: Bool { model.place == .pc }

    var body: some View {
        VStack(spacing: 8) {
            Group {
                if onPC {
                    VolumeSlider(value: model.pcVolume ?? 0) { value, final in
                        model.setPCVolume(value, final: final)
                    }
                    .disabled(!model.isOnline || model.pcVolume == nil)
                } else {
                    VolumeSlider(value: system.level) { value, _ in
                        system.set(value)
                    }
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)
            .background(
                RoundedRectangle(cornerRadius: 26, style: .continuous)
                    .fill(Color(.secondarySystemGroupedBackground))
            )

            Text(onPC ? "Slide to adjust \(model.deskName) volume" : "Slide to adjust iPhone volume")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .contentTransition(.opacity)

            Button("Volume Mixer") {
                showingMixer = true
            }
            .font(.subheadline.weight(.medium))
            .disabled(!onPC || !model.isOnline)
            .opacity(onPC && model.isOnline ? 1 : 0.4)
            .accessibilityHint(onPC ? "Change the volume of each app on your PC" : "Available while your AirPods are on your PC")
        }
        .animation(.easeInOut(duration: 0.2), value: onPC)
        .sheet(isPresented: $showingMixer) {
            MixerView()
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.visible)
        }
    }
}

/// Per-app volume on the PC, like Windows' Volume Mixer.
struct MixerView: View {
    @Environment(HopModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                Section {
                    VolumeSlider(value: model.pcVolume ?? 0) { value, final in
                        model.setPCVolume(value, final: final)
                    }
                    .padding(.vertical, 4)
                } header: {
                    Text(model.deskName)
                }

                Section {
                    if model.mixerApps.isEmpty {
                        Text(model.mixerLoaded ? "No apps are playing sound on \(model.deskName)." : "Loading…")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(model.mixerApps) { app in
                            MixerRow(app: app)
                        }
                    }
                } header: {
                    Text("Apps")
                }
            }
            .navigationTitle("Volume Mixer")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .animation(.default, value: model.mixerApps.map(\.id))
        }
        .onAppear { model.startMixer() }
        .onDisappear { model.stopMixer() }
    }
}

private struct MixerRow: View {
    let app: MixerApp
    @Environment(HopModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(app.name)
                    .lineLimit(1)
                Spacer()
                Text("\(Int((app.level * 100).rounded()))%")
                    .font(.subheadline)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                Button {
                    model.toggleMute(app)
                } label: {
                    Image(systemName: app.muted ? "speaker.slash.fill" : "speaker.wave.2.fill")
                        .contentTransition(.symbolEffect(.replace))
                        .frame(width: 30, height: 30)
                }
                .buttonStyle(.borderless)
                .foregroundStyle(app.muted ? Color.red : Color.accentColor)
                .accessibilityLabel(app.muted ? "Unmute \(app.name)" : "Mute \(app.name)")
            }
            VolumeSlider(value: app.level) { value, final in
                model.setAppVolume(app, level: value, final: final)
            }
            .opacity(app.muted ? 0.45 : 1)
        }
        .padding(.vertical, 4)
    }
}
