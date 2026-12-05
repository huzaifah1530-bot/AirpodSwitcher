import SwiftUI

extension View {
    /// Liquid Glass on iOS 26, a system material before that.
    @ViewBuilder
    func hopGlass(in shape: some Shape, interactive: Bool = false) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            self.glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
        } else {
            self.background(shape.fill(.regularMaterial))
        }
        #else
        self.background(shape.fill(.regularMaterial))
        #endif
    }
}

/// A Control Center–style volume bar: a glass capsule you drag anywhere on,
/// filled from the leading edge.
struct VolumeBar: View {
    let value: Double
    /// SF Symbol for the device being controlled (iPhone or PC).
    let target: String
    var height: CGFloat = 56
    let onChange: (_ value: Double, _ final: Bool) -> Void

    @Environment(\.isEnabled) private var isEnabled
    @State private var dragStart: Double?
    @State private var edgeHits = 0

    var body: some View {
        GeometryReader { geo in
            let width = max(geo.size.width, 1)
            ZStack(alignment: .leading) {
                Rectangle()
                    .fill(Color.primary.opacity(isEnabled ? 0.86 : 0.35))
                    .frame(width: width * value)
                HStack {
                    Image(systemName: "speaker.wave.3.fill", variableValue: value)
                        .font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(value > 0.11 ? AnyShapeStyle(Color(.systemBackground)) : AnyShapeStyle(.secondary))
                        .contentTransition(.symbolEffect(.replace))
                        .frame(width: 26)
                    Spacer()
                    Image(systemName: target)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(value > 0.92 ? AnyShapeStyle(Color(.systemBackground)) : AnyShapeStyle(.secondary))
                }
                .padding(.horizontal, 18)
            }
            .frame(width: width, height: height)
            .clipShape(Capsule())
            .hopGlass(in: Capsule(), interactive: true)
            .contentShape(Capsule())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { gesture in
                        let start = dragStart ?? value
                        if dragStart == nil { dragStart = start }
                        let next = min(max(start + gesture.translation.width / width, 0), 1)
                        if (next == 0 || next == 1), next != value { edgeHits += 1 }
                        onChange(next, false)
                    }
                    .onEnded { gesture in
                        let start = dragStart ?? value
                        dragStart = nil
                        onChange(min(max(start + gesture.translation.width / width, 0), 1), true)
                    }
            )
            .scaleEffect(dragStart == nil ? 1 : 1.015)
            .animation(.spring(response: 0.3, dampingFraction: 0.75), value: dragStart == nil)
        }
        .frame(height: height)
        .sensoryFeedback(.impact(weight: .light), trigger: edgeHits)
        .accessibilityElement()
        .accessibilityLabel("Volume")
        .accessibilityValue("\(Int((value * 100).rounded())) percent")
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: onChange(min(value + 0.0625, 1), true)
            case .decrement: onChange(max(value - 0.0625, 0), true)
            @unknown default: break
            }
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
        VStack(spacing: 12) {
            if onPC {
                VolumeBar(value: model.pcVolume ?? 0, target: "pc") { value, final in
                    model.setPCVolume(value, final: final)
                }
                .disabled(!model.isOnline || model.pcVolume == nil)
            } else {
                VolumeBar(value: system.level, target: "iphone") { value, _ in
                    system.set(value)
                }
            }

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
                    VolumeBar(value: model.pcVolume ?? 0, target: "pc", height: 50) { value, final in
                        model.setPCVolume(value, final: final)
                    }
                    .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
                    .listRowBackground(Color.clear)
                } header: {
                    Text(model.deskName)
                }

                Section {
                    if model.mixerApps.isEmpty {
                        Text("Apps playing sound on \(model.deskName) appear here.")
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
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(app.name)
                    .font(.body)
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
            Slider(
                value: Binding(
                    get: { app.level },
                    set: { model.setAppVolume(app, level: $0, final: false) }
                ),
                in: 0...1,
                onEditingChanged: { editing in
                    if !editing { model.setAppVolume(app, level: app.level, final: true) }
                }
            )
            .opacity(app.muted ? 0.45 : 1)
            .accessibilityLabel("\(app.name) volume")
        }
        .padding(.vertical, 4)
    }
}
