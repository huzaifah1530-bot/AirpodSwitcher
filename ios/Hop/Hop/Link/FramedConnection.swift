import Foundation
import Network

enum LinkError: LocalizedError, Equatable {
    case closed
    case timedOut
    case malformed
    /// The desktop refused the handshake with one of its error codes.
    case rejected(String)
    /// The desktop couldn't prove it holds the key we paired with.
    case wrongDesktop
    case unreachable(String)

    var errorDescription: String? {
        switch self {
        case .closed: "The connection to your PC closed."
        case .timedOut: "Your PC stopped responding. Make sure Hop is running on it and try again."
        case .malformed: "Your PC sent something Hop didn't understand. Make sure both apps are up to date."
        case let .rejected(code):
            switch code {
            case "bad-code": "That code didn't match. Check the code on your PC and try again."
            case "no-pairing": "The pairing code expired. Go back and choose your PC again."
            case "unpaired": "Your PC no longer recognizes this iPhone. Pair again to keep using Hop."
            case "version": "Hop on your PC is a different version. Update both apps."
            default: "Your PC refused the connection (\(code))."
            }
        case .wrongDesktop: "This isn't the PC you paired with."
        case let .unreachable(reason): reason
        }
    }
}

/// Resumes a continuation at most once, from whichever callback gets there first.
final class ResumeOnce: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false

    func claim() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if done { return false }
        done = true
        return true
    }
}

/// `u32 big-endian length ‖ payload` framing over an `NWConnection`.
final class FramedConnection: @unchecked Sendable {
    private let connection: NWConnection
    private let queue = DispatchQueue(label: "hop.link.connection")
    /// Called once if the connection fails after it was established.
    var onFailure: (@Sendable (Error?) -> Void)?

    init(endpoint: NWEndpoint) {
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        tcp.connectionTimeout = 6
        tcp.enableKeepalive = true
        tcp.keepaliveIdle = 15
        let parameters = NWParameters(tls: nil, tcp: tcp)
        parameters.includePeerToPeer = false
        connection = NWConnection(to: endpoint, using: parameters)
    }

    func open(timeout: TimeInterval = 7) async throws {
        let once = ResumeOnce()
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            connection.stateUpdateHandler = { [weak self] state in
                switch state {
                case .ready:
                    if once.claim() { continuation.resume() }
                case let .waiting(error), let .failed(error):
                    if once.claim() {
                        continuation.resume(throwing: LinkError.unreachable(Self.describe(error)))
                    } else {
                        self?.onFailure?(error)
                    }
                case .cancelled:
                    if once.claim() { continuation.resume(throwing: LinkError.closed) } else { self?.onFailure?(nil) }
                default:
                    break
                }
            }
            connection.start(queue: queue)
            queue.asyncAfter(deadline: .now() + timeout) { [weak self] in
                // Found over Bonjour but the TCP connection never completes:
                // almost always Windows Firewall dropping the connection.
                if once.claim() {
                    self?.connection.cancel()
                    continuation.resume(throwing: LinkError.unreachable(
                        "Your PC isn't accepting connections. Open Hop's menu in the system tray and choose “Allow iPhone through Windows Firewall”."
                    ))
                }
            }
        }
    }

    private static func describe(_ error: NWError) -> String {
        if case let .dns(code) = error, code == -65570 {
            return "Hop needs Local Network access. Turn it on in Settings › Privacy & Security › Local Network."
        }
        if case let .posix(code) = error, code == .ECONNREFUSED {
            return "Your PC is on the network, but Hop isn't running on it."
        }
        return "Couldn't reach your PC. Make sure it's awake and on the same Wi-Fi."
    }

    private func receive(exactly count: Int) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            connection.receive(minimumIncompleteLength: count, maximumLength: count) { data, _, _, error in
                if let error {
                    continuation.resume(throwing: error)
                } else if let data, data.count == count {
                    continuation.resume(returning: data)
                } else {
                    continuation.resume(throwing: LinkError.closed)
                }
            }
        }
    }

    /// Reads a frame, closing the connection if none arrives in time.
    /// (Cancelling a Swift task doesn't interrupt `NWConnection.receive`, so
    /// the deadline has to act on the connection itself.)
    func readFrame(timeout: TimeInterval) async throws -> Data {
        let settled = ResumeOnce()
        queue.asyncAfter(deadline: .now() + timeout) { [weak self] in
            if settled.claim() { self?.connection.cancel() }
        }
        do {
            let frame = try await readFrame()
            _ = settled.claim()
            return frame
        } catch {
            throw settled.claim() ? error : LinkError.timedOut
        }
    }

    func readFrame() async throws -> Data {
        let header = try await receive(exactly: 4)
        let length = header.reduce(0) { ($0 << 8) | Int($1) }
        guard length > 0, length <= LinkProtocol.maxFrame else { throw LinkError.malformed }
        return try await receive(exactly: length)
    }

    /// Queues a frame. Synchronous on purpose: frames go out in call order,
    /// which the encrypted session's message counter depends on.
    func send(_ payload: Data) {
        var frame = Data(capacity: payload.count + 4)
        withUnsafeBytes(of: UInt32(payload.count).bigEndian) { frame.append(contentsOf: $0) }
        frame.append(payload)
        connection.send(content: frame, completion: .contentProcessed { [weak self] error in
            if let error { self?.onFailure?(error) }
        })
    }

    func close() {
        connection.stateUpdateHandler = nil
        connection.cancel()
    }
}
