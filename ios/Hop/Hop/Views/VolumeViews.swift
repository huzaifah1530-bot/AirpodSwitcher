import SwiftUI

/// A volume row built on the system `Slider`, so it gets the native look
/// (Liquid Glass on iOS 26, the classic slider before that).
struct VolumeSlider: View {
    let value: Double
    let onChange: (_ value: Double, _ final: Bool) -> Void

    @State private var dragging: Double?

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "speaker.fill")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Slider(
                value: Binding(
                    get: { dragging ?? value },
                    set: { newValue in
                        dragging = newValue
                        onChange(newValue, false)
                    }
                ),
                in: 0...1,
                onEditingChanged: { editing in
                    if !editing {
                        onChange(dragging ?? value, true)
                        dragging = nil
                    }
                }
            )
            .accessibilityLabel("Volume")
            Image(systemName: "speaker.wave.3.fill")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
        }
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
        VStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 6) {
                Label(onPC ? model.deskName : "iPhone", systemImage: onPC ? "pc" : "iphone")
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(.secondary)
                    .contentTransition(.opacity)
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
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .background(
                RoundedRectangle(cornerRadius: 22, style: .continuous)
                    .fill(Color(.secondarySystemGroupedBackground))
            )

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
