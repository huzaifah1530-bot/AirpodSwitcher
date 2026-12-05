import SwiftUI

struct HomeView: View {
    @Environment(HopModel.self) private var model
    @State private var showingSettings = false
    @Namespace private var podsBadge

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                Spacer(minLength: 16)
                HeroView()
                Spacer(minLength: 20)
                destinations
                VolumeSection()
                    .padding(.top, 14)
                StatusFooter()
                    .padding(.top, 14)
                    .frame(minHeight: 56, alignment: .top)
            }
            .padding(.horizontal, 20)
            .padding(.bottom, 8)
            .frame(maxWidth: 520)
            .frame(maxWidth: .infinity)
            .background(Color(.systemGroupedBackground).ignoresSafeArea())
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        showingSettings = true
                    } label: {
                        Image(systemName: "gearshape")
                    }
                    .accessibilityLabel("Settings")
                }
            }
            .sheet(isPresented: $showingSettings) {
                SettingsView()
            }
        }
        .background(RoutePickerPresenter(trigger: model.routePickerRequest).frame(width: 1, height: 1))
        .background(SystemVolumeHost().frame(width: 120, height: 30).allowsHitTesting(false))
        .sensoryFeedback(.success, trigger: model.successCount)
        .sensoryFeedback(.error, trigger: model.failureCount)
    }

    private var destinations: some View {
        HStack(spacing: 12) {
            DestinationTile(
                title: "iPhone",
                symbol: "iphone",
                caption: iPhoneCaption,
                isCurrent: model.place == .iPhone && model.transfer == .idle,
                isWorking: model.transfer == .toIPhone || model.transfer == .awaitingIPhone,
                badgeSymbol: model.device?.symbolName ?? "airpodspro",
                namespace: podsBadge
            ) {
                model.tapped(.iPhone)
            }
            DestinationTile(
                title: model.deskName,
                symbol: "pc",
                caption: pcCaption,
                isCurrent: model.place == .pc && model.transfer != .toIPhone,
                isWorking: model.transfer == .toPC,
                badgeSymbol: model.device?.symbolName ?? "airpodspro",
                namespace: podsBadge
            ) {
                model.tapped(.pc)
            }
        }
        .disabled(model.device == nil)
        .opacity(model.device == nil ? 0.55 : 1)
        .animation(.spring(response: 0.45, dampingFraction: 0.82), value: model.place)
        .animation(.spring(response: 0.45, dampingFraction: 0.82), value: model.transfer)
    }

    private var iPhoneCaption: String {
        switch model.transfer {
        case .toIPhone: return "Moving…"
        case .awaitingIPhone: return "Choose your AirPods"
        default: return model.place == .iPhone ? "Connected" : "Move here"
        }
    }

    private var pcCaption: String {
        if model.transfer == .toPC { return "Moving…" }
        if !model.isOnline { return model.connection == .connecting ? "Connecting…" : "Offline" }
        if model.place == .pc { return model.desk?.pcPlaying == true ? "Playing" : "Connected" }
        return "Move here"
    }
}

// MARK: - Hero

private struct HeroView: View {
    @Environment(HopModel.self) private var model

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: model.device?.symbolName ?? "airpodspro")
                .font(.system(size: 104, weight: .ultraLight))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.primary)
                .contentTransition(.symbolEffect(.replace))
                .symbolEffect(.pulse, options: .repeating, isActive: model.transfer != .idle)
                .frame(height: 136)
                .accessibilityHidden(true)

            title
                .padding(.top, 8)

            Text(status)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .contentTransition(.opacity)
                .animation(.easeInOut(duration: 0.2), value: status)
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var title: some View {
        let name = model.device?.name ?? "AirPods"
        if let desk = model.desk, desk.devices.count > 1 {
            Menu {
                ForEach(desk.devices) { device in
                    Button {
                        model.select(device)
                    } label: {
                        if device.id == model.device?.id {
                            Label(device.name, systemImage: "checkmark")
                        } else {
                            Text(device.name)
                        }
                    }
                }
            } label: {
                HStack(spacing: 6) {
                    Text(name)
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
                .font(.title2.weight(.semibold))
                .foregroundStyle(.primary)
            }
        } else {
            Text(name)
                .font(.title2.weight(.semibold))
                .multilineTextAlignment(.center)
        }
    }

    private var status: String {
        switch model.transfer {
        case .toPC: return "Moving to \(model.deskName)…"
        case .toIPhone: return "Moving to iPhone…"
        case .awaitingIPhone: return "Choose your AirPods to finish"
        case .idle: break
        }
        if model.desk == nil {
            return model.connection == .connecting ? "Connecting to \(model.deskName)…" : "Not connected to \(model.deskName)"
        }
        switch model.place {
        case .pc: return "On \(model.deskName)"
        case .iPhone: return "On this iPhone"
        case .elsewhere: return "Not connected"
        case nil: return "No headphones paired with \(model.deskName)"
        }
    }
}

// MARK: - Tile

private struct DestinationTile: View {
    let title: String
    let symbol: String
    let caption: String
    let isCurrent: Bool
    let isWorking: Bool
    let badgeSymbol: String
    let namespace: Namespace.ID
    let action: () -> Void

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 26, style: .continuous) }

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .top) {
                    Image(systemName: symbol)
                        .font(.system(size: 26))
                        .frame(height: 34, alignment: .center)
                    Spacer(minLength: 8)
                    accessory
                }
                Spacer(minLength: 22)
                Text(title)
                    .font(.headline)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
                Text(caption)
                    .font(.subheadline)
                    .foregroundStyle(isCurrent ? AnyShapeStyle(.white.opacity(0.78)) : AnyShapeStyle(.secondary))
                    .lineLimit(1)
                    .contentTransition(.opacity)
            }
            .padding(16)
            .frame(maxWidth: .infinity, minHeight: 142, alignment: .leading)
            .foregroundStyle(isCurrent ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .background {
                shape.fill(isCurrent ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(Color(.secondarySystemGroupedBackground)))
            }
            .contentShape(shape)
        }
        .buttonStyle(PressableStyle())
        .accessibilityLabel(title)
        .accessibilityValue(caption)
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
    }

    @ViewBuilder
    private var accessory: some View {
        if isCurrent {
            Image(systemName: badgeSymbol)
                .font(.system(size: 14, weight: .semibold))
                .frame(width: 32, height: 32)
                .background(Circle().fill(.white.opacity(0.22)))
                .matchedGeometryEffect(id: "badge", in: namespace)
                .transition(.scale(scale: 0.6).combined(with: .opacity))
        } else if isWorking {
            ProgressView()
                .frame(width: 32, height: 32)
        }
    }
}

// MARK: - Footer

private struct StatusFooter: View {
    @Environment(HopModel.self) private var model

    var body: some View {
        VStack(spacing: 10) {
            if let message = model.message {
                Label(message, systemImage: "exclamationmark.circle.fill")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .transition(.opacity.combined(with: .move(edge: .bottom)))
            } else {
                connectionLine
            }
        }
        .frame(maxWidth: .infinity)
        .animation(.easeInOut(duration: 0.25), value: model.message)
    }

    @ViewBuilder
    private var connectionLine: some View {
        switch model.connection {
        case .online:
            Text(model.desk?.rules.autoClaim == true ? "Moves to \(model.deskName) when it plays audio" : "Connected to \(model.deskName)")
                .font(.footnote)
                .foregroundStyle(.tertiary)
        case .connecting:
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Connecting to \(model.deskName)…")
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
        case let .offline(reason):
            VStack(spacing: 8) {
                Text(reason)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                Button("Try Again") {
                    Task { await model.ensureConnected() }
                }
                .font(.footnote.weight(.semibold))
            }
        }
    }
}
