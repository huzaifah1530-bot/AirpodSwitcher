import SwiftUI
import UIKit

/// First run: what Hop does, choose the PC, enter its code.
struct SetupFlow: View {
    @State private var path: [Step] = []
    @State private var pending: PendingPairing?
    @State private var chosen: DiscoveredDesk?

    enum Step: Hashable {
        case findPC
        case enterCode
    }

    var body: some View {
        NavigationStack(path: $path) {
            WelcomeStep {
                path.append(.findPC)
            }
            .navigationDestination(for: Step.self) { step in
                switch step {
                case .findPC:
                    FindPCStep { desk, pairing in
                        chosen = desk
                        pending = pairing
                        path.append(.enterCode)
                    }
                case .enterCode:
                    if let pending, let chosen {
                        CodeStep(desk: chosen, initial: pending)
                    }
                }
            }
        }
    }
}

// MARK: - Welcome

private struct WelcomeStep: View {
    let next: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 36) {
                    VStack(spacing: 18) {
                        HStack(spacing: 18) {
                            Image(systemName: "iphone")
                                .font(.system(size: 40, weight: .light))
                                .foregroundStyle(.secondary)
                            Image(systemName: "airpodspro")
                                .font(.system(size: 76, weight: .ultraLight))
                            Image(systemName: "pc")
                                .font(.system(size: 40, weight: .light))
                                .foregroundStyle(.secondary)
                        }
                        .symbolRenderingMode(.hierarchical)
                        .frame(height: 110)
                        .accessibilityHidden(true)

                        Text("Welcome to Hop")
                            .font(.largeTitle.bold())
                            .multilineTextAlignment(.center)
                    }
                    .padding(.top, 48)

                    VStack(alignment: .leading, spacing: 26) {
                        Feature(
                            symbol: "arrow.left.arrow.right",
                            title: "One Tap",
                            text: "Move your AirPods between your iPhone and your Windows PC."
                        )
                        Feature(
                            symbol: "waveform",
                            title: "Follows Your Sound",
                            text: "When your PC starts playing, your AirPods can move to it on their own."
                        )
                        Feature(
                            symbol: "lock.fill",
                            title: "Stays on Your Network",
                            text: "iPhone and PC talk directly over Wi-Fi, encrypted. No account, no cloud."
                        )
                    }
                    .padding(.horizontal, 8)
                }
                .padding(.horizontal, 32)
                .frame(maxWidth: 560)
                .frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)

            VStack(spacing: 14) {
                Text("You'll need Hop running on your PC.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                Button(action: next) {
                    Text("Continue")
                        .font(.headline)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 6)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
            }
            .padding(.horizontal, 24)
            .padding(.bottom, 16)
            .frame(maxWidth: 560)
        }
        .toolbar(.hidden, for: .navigationBar)
    }
}

private struct Feature: View {
    let symbol: String
    let title: String
    let text: String

    var body: some View {
        HStack(alignment: .top, spacing: 18) {
            Image(systemName: symbol)
                .font(.system(size: 26))
                .foregroundStyle(Color.accentColor)
                .frame(width: 40)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.headline)
                Text(text)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

// MARK: - Find PC

private struct FindPCStep: View {
    let picked: (DiscoveredDesk, PendingPairing) -> Void

    @Environment(HopModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var browser = DeskBrowser()
    @State private var connecting: String?
    @State private var error: String?

    var body: some View {
        List {
            Section {
                if browser.desks.isEmpty {
                    HStack(spacing: 12) {
                        ProgressView()
                        Text("Looking for PCs on this network…")
                            .foregroundStyle(.secondary)
                    }
                    .padding(.vertical, 6)
                } else {
                    ForEach(browser.desks) { desk in
                        Button {
                            choose(desk)
                        } label: {
                            HStack(spacing: 14) {
                                Image(systemName: "pc")
                                    .font(.title3)
                                    .foregroundStyle(Color.accentColor)
                                    .frame(width: 30)
                                Text(desk.name)
                                    .foregroundStyle(.primary)
                                Spacer()
                                if connecting == desk.id {
                                    ProgressView()
                                } else {
                                    Image(systemName: "chevron.right")
                                        .font(.footnote.weight(.semibold))
                                        .foregroundStyle(.tertiary)
                                }
                            }
                            .padding(.vertical, 4)
                        }
                        .disabled(connecting != nil)
                    }
                }
            } header: {
                Text("PCs Running Hop")
            } footer: {
                if let error {
                    Text(error).foregroundStyle(.red)
                } else {
                    Text("Hop for Windows lives in the system tray. Your iPhone and PC need to be on the same Wi-Fi network.")
                }
            }

            if browser.localNetworkDenied {
                Section {
                    Button("Open Settings") {
                        if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                    }
                } footer: {
                    Text("Hop needs Local Network access to find your PC.")
                }
            }

            Section {
                Button("Get Hop for Windows") {
                    openURL(HopLinks.releases)
                }
            }
        }
        .navigationTitle("Choose Your PC")
        .onAppear { browser.start() }
        .onDisappear { browser.stop() }
    }

    private func choose(_ desk: DiscoveredDesk) {
        connecting = desk.id
        error = nil
        Task {
            do {
                let pending = try await LinkSession.requestPairing(endpoint: desk.endpoint, phoneName: model.phoneName)
                connecting = nil
                picked(desk, pending)
            } catch {
                connecting = nil
                self.error = (error as? LinkError)?.errorDescription ?? "Couldn't reach \(desk.name)."
            }
        }
    }
}

// MARK: - Code

private struct CodeStep: View {
    let desk: DiscoveredDesk

    @Environment(HopModel.self) private var model
    @State private var pending: PendingPairing?
    @State private var code = ""
    @State private var verifying = false
    @State private var error: String?
    @State private var attempts: CGFloat = 0
    @State private var finished = false

    init(desk: DiscoveredDesk, initial: PendingPairing) {
        self.desk = desk
        _pending = State(initialValue: initial)
    }

    var body: some View {
        VStack(spacing: 28) {
            VStack(spacing: 10) {
                Image(systemName: "pc")
                    .font(.system(size: 44, weight: .light))
                    .foregroundStyle(.secondary)
                    .padding(.bottom, 6)
                    .accessibilityHidden(true)
                Text("Enter Code")
                    .font(.title.bold())
                Text("Type the 6-digit code shown on \(desk.name).")
                    .font(.body)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            .padding(.top, 24)

            CodeEntryField(code: $code, disabled: verifying)
                .modifier(Shake(attempts: attempts))
                .onChange(of: code) { _, value in
                    if value.count == 6 { verify(value) }
                    if !value.isEmpty { error = nil }
                }

            Group {
                if verifying {
                    ProgressView()
                } else if let error {
                    Text(error)
                        .font(.footnote)
                        .foregroundStyle(.red)
                        .multilineTextAlignment(.center)
                } else {
                    Text("The code is in a notification from Hop, and in its menu in the system tray.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
            }
            .frame(minHeight: 44)

            Spacer()
        }
        .padding(.horizontal, 28)
        .frame(maxWidth: 520)
        .frame(maxWidth: .infinity)
        .background(Color(.systemGroupedBackground).ignoresSafeArea())
        .navigationBarTitleDisplayMode(.inline)
        .sensoryFeedback(.error, trigger: attempts)
        .onDisappear {
            if !finished { pending?.cancel() }
        }
    }

    private func verify(_ value: String) {
        guard !verifying else { return }
        verifying = true
        Task {
            do {
                // A rejected code closes the connection, so retries start a fresh one.
                let current: PendingPairing
                if let pending {
                    current = pending
                } else {
                    current = try await LinkSession.requestPairing(endpoint: desk.endpoint, phoneName: model.phoneName)
                }
                pending = nil
                let session = try await LinkSession.completePairing(current, code: value, identity: model.identity, phoneName: model.phoneName)
                finished = true
                model.finishPairing(session, pending: current, discovered: desk)
            } catch {
                verifying = false
                code = ""
                withAnimation(.linear(duration: 0.4)) { attempts += 1 }
                self.error = (error as? LinkError)?.errorDescription ?? "Couldn't pair with \(desk.name). Try again."
            }
        }
    }
}

/// Six digit boxes over an invisible number-pad field.
private struct CodeEntryField: View {
    @Binding var code: String
    var disabled: Bool
    @FocusState private var focused: Bool

    var body: some View {
        ZStack {
            TextField("", text: $code)
                .keyboardType(.numberPad)
                .textContentType(.oneTimeCode)
                .focused($focused)
                .disabled(disabled)
                .frame(width: 1, height: 1)
                .opacity(0.01)
                .onChange(of: code) { _, value in
                    let digits = String(value.filter(\.isASCIIDigit).prefix(6))
                    if digits != value { code = digits }
                }
                .accessibilityLabel("Pairing code")

            HStack(spacing: 8) {
                ForEach(0..<6, id: \.self) { index in
                    box(index)
                    if index == 2 {
                        Text("–").foregroundStyle(.tertiary).accessibilityHidden(true)
                    }
                }
            }
            .accessibilityHidden(true)
        }
        .contentShape(Rectangle())
        .onTapGesture { focused = true }
        .onAppear { focused = true }
    }

    private func box(_ index: Int) -> some View {
        let characters = Array(code)
        let digit = index < characters.count ? String(characters[index]) : ""
        let active = focused && !disabled && index == min(characters.count, 5)
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        return Text(digit)
            .font(.system(size: 28, weight: .semibold, design: .rounded))
            .monospacedDigit()
            .frame(width: 44, height: 56)
            .background(shape.fill(Color(.secondarySystemGroupedBackground)))
            .overlay(shape.strokeBorder(active ? Color.accentColor : .clear, lineWidth: 2))
            .animation(.easeOut(duration: 0.15), value: active)
    }
}

private extension Character {
    var isASCIIDigit: Bool { ("0"..."9").contains(self) }
}
