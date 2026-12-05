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
        if place != before { reloadControls() }
    }

    /// Asks Control Center to re-read the AirPods toggle's state.
    private func reloadControls() {
        if #available(iOS 18.0, *) {
            ControlCenter.shared.reloadControls(ofKind: HopControlKind.location)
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
        reloadControls()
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
        defer { if !isActive { disconnect() } }
        guard await ensureConnected(), let session, let device else { return connectionProblem }

        if target == .pc {
            if device.onPc { return "\(device.name) is already on \(deskName)." }
            let result = await session.perform(claim: true, deviceId: device.id)
            reloadControls()
            return result.ok ? "Moved \(device.name) to \(deskName)." : (result.reason ?? "Couldn't move them.")
        }
        if !device.onPc, route.isPlaying(through: device) { return "\(device.name) is already on this iPhone." }
        let result = await session.perform(claim: false, deviceId: device.id)
        guard result.ok else { return result.reason ?? "Couldn't move them." }
        let arrived = await waitForIPhone(seconds: 4)
        reloadControls()
        return arrived
            ? "\(device.name) is back on your iPhone."
            : "\(deskName) let go of \(device.name). Play something on your iPhone, or choose them in Control Center."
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
