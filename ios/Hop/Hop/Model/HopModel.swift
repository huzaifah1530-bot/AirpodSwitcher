import Foundation
import Network
import Observation
import UIKit
import WidgetKit

/// App state: the paired PC, the live link to it, and where the AirPods are.
@MainActor
@Observable
final class HopModel {
    static let shared = HopModel()

    enum Connection: Equatable {
        case connecting
        case online
        case offline(String)
    }

    enum Place: Equatable {
        case iPhone
        case pc
        case elsewhere
    }

    enum Transfer: Equatable {
        case idle
        case toPC
        case toIPhone
        /// Released by the PC; waiting for iOS (or the user, via the system
        /// route picker) to connect them here.
        case awaitingIPhone
    }

    private(set) var pairing: DeskPairing?
    private(set) var connection: Connection = .connecting
    private(set) var desk: DeskState?
    private(set) var transfer: Transfer = .idle
    private(set) var message: String?
    /// Bumped to drive `.sensoryFeedback`.
    private(set) var successCount = 0
    private(set) var failureCount = 0
    /// Bumped to ask the view to open the system audio route picker.
    private(set) var routePickerRequest = 0
    let route = AudioRouteMonitor()

    /// Rules the user just changed, shown until the PC confirms them.
    private var localRules: Rules?
    /// PC volume while the user drags, so the PC's echoes don't fight the finger.
    private var localPCVolume: Double?
    private(set) var mixer: [MixerApp] = []
    /// False until the PC has answered at least one mixer request.
    private(set) var mixerLoaded = false
    /// Per-app levels being dragged, keyed by app id.
    private var localAppLevels: [String: Double] = [:]

    /// Moves in progress; Control Center refreshes wait until it's back to 0.
    @ObservationIgnored private var controlHolds = 0
    @ObservationIgnored private var lastVolumeSend = Date.distantPast
    @ObservationIgnored private var volumeSettleTask: Task<Void, Never>?
    @ObservationIgnored private var mixerTask: Task<Void, Never>?
    @ObservationIgnored private var appSettleTasks: [String: Task<Void, Never>] = [:]

    @ObservationIgnored private var session: LinkSession?
    @ObservationIgnored private var connectTask: Task<Bool, Never>?
    @ObservationIgnored private var messageTask: Task<Void, Never>?
    @ObservationIgnored private var isActive = false
    let identity = PairingStore.identity()

    private init() {
        pairing = PairingStore.desk()
    }

    // MARK: Derived state

    var phoneName: String { UIDevice.current.name }

    var device: DeviceInfo? {
        guard let desk else { return nil }
        return desk.devices.first { $0.id == desk.preferredId } ?? desk.devices.first
    }

    var place: Place? {
        guard let device else { return nil }
        if device.onPc { return .pc }
        if route.isPlaying(through: device) { return .iPhone }
        return .elsewhere
    }

    var deskName: String { desk?.deskName ?? pairing?.name ?? "PC" }
    var isOnline: Bool { connection == .online }
    var rules: Rules { localRules ?? desk?.rules ?? .default }

    // MARK: Lifecycle

    func sceneBecameActive() {
        isActive = true
        route.refresh()
        SystemVolume.shared.refresh()
        Task { await ensureConnected() }
    }

    func sceneEnteredBackground() {
        isActive = false
        if transfer == .idle { disconnect() }
    }

    private func disconnect() {
        session?.close()
        session = nil
    }

    /// Connects if needed. Concurrent callers share one attempt.
    @discardableResult
    func ensureConnected() async -> Bool {
        if session != nil { return true }
        guard let pairing else { return false }
        if let connectTask { return await connectTask.value }
        let task = Task { await self.connect(to: pairing) }
        connectTask = task
        let ok = await task.value
        connectTask = nil
        return ok
    }

    private func connect(to pairing: DeskPairing) async -> Bool {
        if !isOnline { connection = .connecting }
        let (endpoints, found) = await DeskLocator.endpoints(for: pairing)
        if let found {
            remember(found)
        }
        guard !endpoints.isEmpty else {
            connection = .offline("Can't find \(pairing.name). Make sure Hop is running on your PC and both are on the same Wi-Fi.")
            return false
        }

        var lastError: Error?
        for endpoint in endpoints {
            do {
                let session = try await LinkSession.connect(
                    endpoint: endpoint,
                    identity: identity,
                    phoneName: phoneName,
                    desk: self.pairing ?? pairing
                )
                adopt(session)
                return true
            } catch let LinkError.rejected(code) where code == "unpaired" {
                connection = .offline(LinkError.rejected(code).errorDescription ?? "")
                return false
            } catch {
                lastError = error
            }
        }
        let reason = (lastError as? LinkError)?.errorDescription
        connection = .offline(reason ?? "Couldn't reach \(pairing.name).")
        return false
    }

    /// Keeps the stored address and name current so the fallback path works.
    private func remember(_ found: DiscoveredDesk) {
        guard var pairing, pairing.deskId == found.id else { return }
        let updated = DeskPairing(deskId: pairing.deskId, name: found.name, deskPub: pairing.deskPub, host: found.host ?? pairing.host, port: found.port ?? pairing.port)
        if updated != pairing {
            pairing = updated
            self.pairing = pairing
            PairingStore.save(pairing)
        }
    }

    private func adopt(_ session: LinkSession) {
        self.session = session
        desk = session.lastState
        connection = .online
        session.onState = { [weak self] state in
            self?.apply(state)
        }
        session.onMixer = { [weak self] apps in
            self?.mixer = apps
            self?.mixerLoaded = true
        }
        session.onClose = { [weak self, weak session] _ in
            guard let self, let session else { return }
            self.sessionClosed(session)
        }
    }

    private func apply(_ state: DeskState) {
        let before = place
        desk = state
        if localRules == state.rules { localRules = nil }
        route.refresh()
        if place != before { refreshControls() }
    }

    /// Refreshes the Control Center controls, except while a move is in
    /// progress. Mid-move the AirPods are briefly on neither device, and the
    /// control (which can only see the iPhone's audio route) would read that
    /// as "on PC" and flicker. iOS keeps showing the tapped state while the
    /// move runs; the controls refresh once when it's settled.
    func refreshControls() {
        if controlHolds > 0 { return }
        Self.reloadControls()
    }

    private func holdControls() {
        controlHolds += 1
    }

    private func releaseControls() {
        controlHolds = max(0, controlHolds - 1)
        if controlHolds == 0 { Self.reloadControls() }
    }

    /// Asks Control Center to re-read every Hop control, so the lit tile
    /// follows the AirPods.
    nonisolated static func reloadControls() {
        if #available(iOS 18.0, *) {
            for kind in [HopControlKind.location, HopControlKind.toPC, HopControlKind.toIPhone] {
                ControlCenter.shared.reloadControls(ofKind: kind)
            }
        }
    }

    private func sessionClosed(_ closed: LinkSession) {
        guard session === closed else { return }
        session = nil
        guard isActive else { return }
        connection = .offline("Lost the connection to \(deskName).")
        Task {
            try? await Task.sleep(for: .seconds(2))
            if self.isActive { await self.ensureConnected() }
        }
    }

    // MARK: Switching

    func tapped(_ target: Place) {
        if target == .iPhone, transfer == .awaitingIPhone {
            routePickerRequest += 1
            return
        }
        guard transfer == .idle, place != target else { return }
        Task { await move(to: target) }
    }

    func move(to target: Place) async {
        guard transfer == .idle, target != .elsewhere else { return }
        holdControls()
        defer { releaseControls() }
        guard await ensureConnected(), let session, let device else {
            fail(connectionProblem)
            return
        }

        if target == .pc {
            transfer = .toPC
            let result = await session.perform(claim: true, deviceId: device.id)
            transfer = .idle
            result.ok ? succeed() : fail(result.reason)
            return
        }

        transfer = .toIPhone
        let result = await session.perform(claim: false, deviceId: device.id)
        guard result.ok else {
            transfer = .idle
            fail(result.reason)
            return
        }
        transfer = .awaitingIPhone
        // Released AirPods usually reconnect to the iPhone on their own…
        if await waitForIPhone(seconds: 3) {
            transfer = .idle
            succeed()
            return
        }
        // …and when they don't, the system picker finishes it in one tap.
        routePickerRequest += 1
        let arrived = await waitForIPhone(seconds: 45)
        transfer = .idle
        if arrived { succeed() }
    }

    private func waitForIPhone(seconds: Double) async -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
            route.refresh()
            if let device, route.isPlaying(through: device) { return true }
            try? await Task.sleep(for: .milliseconds(250))
        }
        return false
    }

    private var connectionProblem: String {
        if case let .offline(reason) = connection { return reason }
        if desk != nil, device == nil { return "No Bluetooth headphones are paired with \(deskName)." }
        return "Couldn't reach \(deskName)."
    }

    private func succeed() {
        message = nil
        successCount += 1
        refreshControls()
    }

    private func fail(_ reason: String?) {
        failureCount += 1
        show(reason ?? "Something went wrong. Try again.")
    }

    private func show(_ text: String) {
        message = text
        messageTask?.cancel()
        messageTask = Task {
            try? await Task.sleep(for: .seconds(6))
            if !Task.isCancelled { self.message = nil }
        }
    }

    // MARK: Shortcuts

    /// Used by App Intents, which may run with the app in the background.
    func runShortcut(to target: Place) async -> String {
        guard pairing != nil else { return "Open Hop and pair it with your PC first." }
        holdControls()
        defer {
            releaseControls()
            if !isActive { disconnect() }
        }
        guard await ensureConnected(), let session, let device else { return connectionProblem }

        if target == .pc {
            if device.onPc { return "\(device.name) is already on \(deskName)." }
            let result = await session.perform(claim: true, deviceId: device.id)
            return result.ok ? "Moved \(device.name) to \(deskName)." : (result.reason ?? "Couldn't move them.")
        }
        if !device.onPc, route.isPlaying(through: device) { return "\(device.name) is already on this iPhone." }
        let result = await session.perform(claim: false, deviceId: device.id)
        guard result.ok else { return result.reason ?? "Couldn't move them." }
        // Wait long enough for the iPhone to pick them up, so the control's
        // final refresh shows where they actually ended up.
        let arrived = await waitForIPhone(seconds: 8)
        return arrived
            ? "\(device.name) is back on your iPhone."
            : "\(deskName) let go of \(device.name). Play something on your iPhone, or choose them in Control Center."
    }

    // MARK: Volume

    var pcVolume: Double? { localPCVolume ?? desk?.volume }

    /// Sends at most ~16 updates a second while dragging, and always the final value.
    func setPCVolume(_ level: Double, final: Bool) {
        let level = min(max(level, 0), 1)
        localPCVolume = level
        volumeSettleTask?.cancel()
        if final || Date().timeIntervalSince(lastVolumeSend) > 0.06 {
            lastVolumeSend = Date()
            session?.send(.setVolume(level))
        }
        if final {
            // Hand back to the PC's reported value once it has caught up.
            volumeSettleTask = Task {
                try? await Task.sleep(for: .seconds(1.2))
                if !Task.isCancelled { self.localPCVolume = nil }
            }
        }
    }

    /// The mixer rows, with any level the user is dragging laid over the PC's.
    var mixerApps: [MixerApp] {
        mixer.map { app in
            guard let level = localAppLevels[app.id] else { return app }
            return MixerApp(id: app.id, name: app.name, level: level, muted: app.muted)
        }
    }

    func setAppVolume(_ app: MixerApp, level: Double, final: Bool) {
        localAppLevels[app.id] = level
        appSettleTasks[app.id]?.cancel()
        if final || Date().timeIntervalSince(lastVolumeSend) > 0.06 {
            lastVolumeSend = Date()
            session?.send(.setAppVolume(id: app.id, level: level, muted: nil))
        }
        if final {
            appSettleTasks[app.id] = Task {
                try? await Task.sleep(for: .seconds(1.2))
                if !Task.isCancelled { self.localAppLevels[app.id] = nil }
            }
        }
    }

    func toggleMute(_ app: MixerApp) {
        session?.send(.setAppVolume(id: app.id, level: nil, muted: !app.muted))
    }

    /// Polls the PC's mixer while the mixer sheet is open.
    func startMixer() {
        mixerTask?.cancel()
        mixerTask = Task {
            while !Task.isCancelled {
                self.session?.send(.mixer)
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    func stopMixer() {
        mixerTask?.cancel()
        mixerTask = nil
    }

    // MARK: Settings

    func setRules(_ rules: Rules) {
        localRules = rules
        session?.send(.setRules(rules))
    }

    func select(_ device: DeviceInfo) {
        session?.send(.setPreferred(deviceId: device.id))
    }

    func finishPairing(_ session: LinkSession, pending: PendingPairing, discovered: DiscoveredDesk?) {
        let pairing = DeskPairing(
            deskId: pending.deskId,
            name: pending.deskName,
            deskPub: pending.deskPub,
            host: discovered?.host,
            port: discovered?.port
        )
        PairingStore.save(pairing)
        self.pairing = pairing
        isActive = true
        adopt(session)
        successCount += 1
    }

    func forgetDesk() {
        let session = session
        self.session = nil
        session?.send(.unpair)
        // Give the unpair message a moment to leave before closing.
        Task {
            try? await Task.sleep(for: .milliseconds(400))
            session?.close()
        }
        PairingStore.forgetDesk()
        pairing = nil
        desk = nil
        localRules = nil
        connection = .connecting
    }
}
