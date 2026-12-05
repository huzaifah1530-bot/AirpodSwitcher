import Foundation

/// Wire messages. Mirrors `desktop/src/link/proto.rs`.
enum LinkProtocol {
    static let version = 1
    static let serviceType = "_hop._tcp"
    static let maxFrame = 64 * 1024
}

// MARK: - Shared models

struct Rules: Codable, Equatable {
    var autoClaim: Bool
    var autoRelease: Bool
    var idleMinutes: Int
    var makeDefault: Bool

    static let `default` = Rules(autoClaim: true, autoRelease: false, idleMinutes: 10, makeDefault: true)
}

struct DeviceInfo: Codable, Equatable, Hashable, Identifiable {
    let id: String
    let name: String
    /// `airpods`, `airpods-pro`, `airpods-max`, `beats` or `headphones`.
    let kind: String
    let onPc: Bool

    var symbolName: String {
        switch kind {
        case "airpods-pro": "airpodspro"
        case "airpods-max": "airpodsmax"
        case "airpods": "airpods"
        case "beats": "beats.headphones"
        default: "headphones"
        }
    }
}

struct DeskState: Decodable, Equatable {
    let deskName: String
    let devices: [DeviceInfo]
    let preferredId: String?
    let pcPlaying: Bool
    let rules: Rules
    let busy: String?
    let appVersion: String?
    /// PC master volume, 0–1. Missing from listeners older than 1.1.
    let volume: Double?
}

/// One row of the PC's volume mixer.
struct MixerApp: Decodable, Equatable, Identifiable {
    /// Process id, or "system" for System Sounds.
    let id: String
    let name: String
    let level: Double
    let muted: Bool
}

// MARK: - Handshake (plaintext)

struct PairRequestMessage: Encodable {
    var t = "pair-request"
    let name: String
}

struct HelloMessage: Encodable {
    var t = "hello"
    var v = LinkProtocol.version
    let deviceId: String
    let name: String
    let pub: String
    let eph: String
    let nonce: String
    let proof: String?

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(t, forKey: .t)
        try c.encode(v, forKey: .v)
        try c.encode(deviceId, forKey: .deviceId)
        try c.encode(name, forKey: .name)
        try c.encode(pub, forKey: .pub)
        try c.encode(eph, forKey: .eph)
        try c.encode(nonce, forKey: .nonce)
        try c.encodeIfPresent(proof, forKey: .proof)
    }

    private enum CodingKeys: String, CodingKey {
        case t, v, deviceId, name, pub, eph, nonce, proof
    }
}

/// Any handshake frame from the desktop; which fields are set depends on `t`.
struct HandshakeReply: Decodable {
    let t: String
    let deskId: String?
    let name: String?
    let pub: String?
    let eph: String?
    let nonce: String?
    let confirm: String?
    let code: String?
}

// MARK: - Session (encrypted)

enum PhoneMessage: Encodable {
    case status
    case ping
    case claim(rid: UInt32, deviceId: String?)
    case release(rid: UInt32, deviceId: String?)
    case setPreferred(deviceId: String)
    case setRules(Rules)
    case unpair
    case setVolume(Double)
    case mixer
    case setAppVolume(id: String, level: Double?, muted: Bool?)

    private enum Key: String, CodingKey {
        case t, rid, deviceId, rules, level, id, muted
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        switch self {
        case .status:
            try c.encode("status", forKey: .t)
        case .ping:
            try c.encode("ping", forKey: .t)
        case let .claim(rid, deviceId):
            try c.encode("claim", forKey: .t)
            try c.encode(rid, forKey: .rid)
            try c.encodeIfPresent(deviceId, forKey: .deviceId)
        case let .release(rid, deviceId):
            try c.encode("release", forKey: .t)
            try c.encode(rid, forKey: .rid)
            try c.encodeIfPresent(deviceId, forKey: .deviceId)
        case let .setPreferred(deviceId):
            try c.encode("set-preferred", forKey: .t)
            try c.encode(deviceId, forKey: .deviceId)
        case let .setRules(rules):
            try c.encode("set-rules", forKey: .t)
            try c.encode(rules, forKey: .rules)
        case .unpair:
            try c.encode("unpair", forKey: .t)
        case let .setVolume(level):
            try c.encode("set-volume", forKey: .t)
            try c.encode(level, forKey: .level)
        case .mixer:
            try c.encode("mixer", forKey: .t)
        case let .setAppVolume(id, level, muted):
            try c.encode("set-app-volume", forKey: .t)
            try c.encode(id, forKey: .id)
            try c.encodeIfPresent(level, forKey: .level)
            try c.encodeIfPresent(muted, forKey: .muted)
        }
    }
}

enum DeskMessage {
    case state(DeskState)
    case result(rid: UInt32, ok: Bool, reason: String?)
    case mixer([MixerApp])
    case pong
    /// A message type this build doesn't know. Ignored.
    case unknown

    private struct Tag: Decodable { let t: String }
    private struct ResultBody: Decodable {
        let rid: UInt32
        let ok: Bool
        let reason: String?
    }
    private struct MixerBody: Decodable {
        let apps: [MixerApp]
    }

    static func decode(_ data: Data) -> DeskMessage {
        let decoder = JSONDecoder()
        guard let tag = try? decoder.decode(Tag.self, from: data) else { return .unknown }
        switch tag.t {
        case "state":
            return (try? decoder.decode(DeskState.self, from: data)).map(DeskMessage.state) ?? .unknown
        case "result":
            guard let body = try? decoder.decode(ResultBody.self, from: data) else { return .unknown }
            return .result(rid: body.rid, ok: body.ok, reason: body.reason)
        case "mixer":
            return (try? decoder.decode(MixerBody.self, from: data)).map { .mixer($0.apps) } ?? .unknown
        case "pong":
            return .pong
        default:
            return .unknown
        }
    }
}
