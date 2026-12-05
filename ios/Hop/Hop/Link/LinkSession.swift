import CryptoKit
import Foundation
import Network

/// This iPhone's long-lived identity on the link.
struct PhoneIdentity {
    let deviceId: String
    let key: Curve25519.KeyAgreement.PrivateKey

    var publicKey: Data { key.publicKey.rawRepresentation }
}

/// A desktop that has shown a pairing code and is waiting for it.
struct PendingPairing {
    fileprivate let connection: FramedConnection
    let deskId: String
    let deskName: String
    let deskPub: Data
    let endpoint: NWEndpoint

    /// Drops the waiting connection (the user backed out of code entry).
    func cancel() {
        connection.close()
    }
}

struct OperationResult {
    let ok: Bool
    let reason: String?
}

/// An authenticated, encrypted session with one desktop.
@MainActor
final class LinkSession {
    let deskId: String
    let deskName: String
    private(set) var lastState: DeskState?

    var onState: ((DeskState) -> Void)?
    var onMixer: (([MixerApp]) -> Void)?
    var onClose: ((Error?) -> Void)?

    private let connection: FramedConnection
    private var sealer: LinkSealer
    private var opener: LinkOpener
    private var nextRid: UInt32 = 1
    private var pending: [UInt32: CheckedContinuation<OperationResult, Never>] = [:]
    private var readTask: Task<Void, Never>?
    private var pingTask: Task<Void, Never>?
    private var closed = false

    private init(connection: FramedConnection, keys: LinkCrypto.SessionKeys, deskId: String, deskName: String) {
        self.connection = connection
        self.sealer = LinkSealer(key: keys.phoneToDesk)
        self.opener = LinkOpener(key: keys.deskToPhone)
        self.deskId = deskId
        self.deskName = deskName
    }

    // MARK: Establishing

    /// Asks the desktop to show a pairing code. The connection stays open
    /// while the user types it.
    static func requestPairing(endpoint: NWEndpoint, phoneName: String) async throws -> PendingPairing {
        let connection = FramedConnection(endpoint: endpoint)
        try await connection.open()
        do {
            connection.send(try JSONEncoder().encode(PairRequestMessage(name: phoneName)))
            let reply = try await readHandshake(connection)
            guard reply.t == "pair-shown", let deskId = reply.deskId, let pub = reply.pub.flatMap({ Data(base64Encoded: $0) }),
                  pub.count == 32
            else { throw LinkError.malformed }
            return PendingPairing(connection: connection, deskId: deskId, deskName: reply.name ?? "PC", deskPub: pub, endpoint: endpoint)
        } catch {
            connection.close()
            throw error
        }
    }

    /// Finishes pairing with the code the user typed.
    static func completePairing(_ pairing: PendingPairing, code: String, identity: PhoneIdentity, phoneName: String) async throws -> LinkSession {
        try await handshake(
            connection: pairing.connection,
            identity: identity,
            phoneName: phoneName,
            deskPub: pairing.deskPub,
            expectedDeskId: pairing.deskId,
            code: code
        )
    }

    /// Reconnects to an already-paired desktop.
    static func connect(endpoint: NWEndpoint, identity: PhoneIdentity, phoneName: String, desk: DeskPairing) async throws -> LinkSession {
        let connection = FramedConnection(endpoint: endpoint)
        try await connection.open()
        return try await handshake(
            connection: connection,
            identity: identity,
            phoneName: phoneName,
            deskPub: desk.deskPub,
            expectedDeskId: desk.deskId,
            code: nil
        )
    }

    private static func readHandshake(_ connection: FramedConnection) async throws -> HandshakeReply {
        let frame = try await connection.readFrame(timeout: 10)
        guard let reply = try? JSONDecoder().decode(HandshakeReply.self, from: frame) else { throw LinkError.malformed }
        if reply.t == "error" { throw LinkError.rejected(reply.code ?? "unknown") }
        return reply
    }

    private static func handshake(
        connection: FramedConnection,
        identity: PhoneIdentity,
        phoneName: String,
        deskPub: Data,
        expectedDeskId: String,
        code: String?
    ) async throws -> LinkSession {
        do {
            let ephemeral = Curve25519.KeyAgreement.PrivateKey()
            let ephemeralPub = ephemeral.publicKey.rawRepresentation
            let nonce = LinkCrypto.randomBytes(16)
            let proof = code.map {
                LinkCrypto.phoneProof(code: $0, phonePub: identity.publicKey, phoneEph: ephemeralPub, phoneNonce: nonce, deskPub: deskPub)
            }
            let hello = HelloMessage(
                deviceId: identity.deviceId,
                name: phoneName,
                pub: identity.publicKey.base64EncodedString(),
                eph: ephemeralPub.base64EncodedString(),
                nonce: nonce.base64EncodedString(),
                proof: proof?.base64EncodedString()
            )
            connection.send(try JSONEncoder().encode(hello))

            let reply = try await readHandshake(connection)
            guard reply.t == "hello-ok",
                  reply.deskId == expectedDeskId,
                  let deskEph = reply.eph.flatMap({ Data(base64Encoded: $0) }), deskEph.count == 32,
                  let deskNonce = reply.nonce.flatMap({ Data(base64Encoded: $0) }), deskNonce.count == 16
            else { throw reply.t == "hello-ok" ? LinkError.wrongDesktop : LinkError.malformed }

            if let code {
                let expected = LinkCrypto.deskConfirm(code: code, deskPub: deskPub, deskEph: deskEph, deskNonce: deskNonce, phonePub: identity.publicKey)
                guard let confirm = reply.confirm.flatMap({ Data(base64Encoded: $0) }),
                      LinkCrypto.constantTimeEqual(confirm, expected)
                else { throw LinkError.wrongDesktop }
            }

            let keys = LinkCrypto.deriveSession(
                staticShared: try LinkCrypto.agree(identity.key, with: deskPub),
                ephemeralShared: try LinkCrypto.agree(ephemeral, with: deskEph),
                phoneNonce: nonce,
                deskNonce: deskNonce
            )
            let session = LinkSession(connection: connection, keys: keys, deskId: expectedDeskId, deskName: reply.name ?? "PC")

            // The desktop's first encrypted frame is its state. It only opens
            // if the desktop holds the private key we pinned.
            let first = try await connection.readFrame(timeout: 10)
            guard let plain = try? session.opener.open(first), case let .state(state) = DeskMessage.decode(plain) else {
                throw LinkError.wrongDesktop
            }
            session.lastState = state
            session.start()
            return session
        } catch {
            connection.close()
            throw error
        }
    }

    // MARK: Running

    private func start() {
        connection.onFailure = { [weak self] error in
            Task { @MainActor in self?.finish(error) }
        }
        readTask = Task { [weak self] in
            await self?.readLoop()
        }
        pingTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(20))
                guard let self, !Task.isCancelled else { return }
                self.send(.ping)
            }
        }
    }

    private func readLoop() async {
        do {
            while !closed {
                let frame = try await connection.readFrame()
                let plain = try opener.open(frame)
                handle(DeskMessage.decode(plain))
            }
        } catch {
            finish(error)
        }
    }

    private func handle(_ message: DeskMessage) {
        switch message {
        case let .state(state):
            lastState = state
            onState?(state)
        case let .result(rid, ok, reason):
            pending.removeValue(forKey: rid)?.resume(returning: OperationResult(ok: ok, reason: reason))
        case let .mixer(apps):
            onMixer?(apps)
        case .pong, .unknown:
            break
        }
    }

    func send(_ message: PhoneMessage) {
        guard !closed, let json = try? JSONEncoder().encode(message), let sealed = try? sealer.seal(json) else { return }
        connection.send(sealed)
    }

    /// Sends a claim or release and waits for the desktop's answer.
    func perform(claim: Bool, deviceId: String?) async -> OperationResult {
        guard !closed else { return OperationResult(ok: false, reason: LinkError.closed.errorDescription) }
        let rid = nextRid
        nextRid += 1
        send(claim ? .claim(rid: rid, deviceId: deviceId) : .release(rid: rid, deviceId: deviceId))
        return await withCheckedContinuation { continuation in
            pending[rid] = continuation
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(20))
                self?.pending.removeValue(forKey: rid)?
                    .resume(returning: OperationResult(ok: false, reason: LinkError.timedOut.errorDescription))
            }
        }
    }

    func close() {
        finish(nil)
    }

    private func finish(_ error: Error?) {
        guard !closed else { return }
        closed = true
        readTask?.cancel()
        pingTask?.cancel()
        connection.close()
        for continuation in pending.values {
            continuation.resume(returning: OperationResult(ok: false, reason: LinkError.closed.errorDescription))
        }
        pending.removeAll()
        onClose?(error)
    }
}
