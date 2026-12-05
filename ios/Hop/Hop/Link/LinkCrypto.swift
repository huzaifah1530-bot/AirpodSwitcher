import CryptoKit
import Foundation

/// Link cryptography. Byte-for-byte compatible with
/// `desktop/src/link/crypto.rs`; `desktop/interop/kat.json` pins both sides
/// and CI checks this file against it. See `docs/protocol.md`.
///
/// Only Foundation and CryptoKit may be imported here: the interop job
/// compiles this file on its own with `swiftc`.
enum LinkCrypto {
    static let linkInfo = Data("hop-link-v1".utf8)
    static let phoneProofLabel = Data("hop-pair-phone-v1".utf8)
    static let deskConfirmLabel = Data("hop-pair-desk-v1".utf8)

    static func randomBytes(_ count: Int) -> Data {
        SymmetricKey(size: SymmetricKeySize(bitCount: count * 8)).withUnsafeBytes { Data($0) }
    }

    /// Raw X25519 shared secret.
    static func agree(_ privateKey: Curve25519.KeyAgreement.PrivateKey, with publicKey: Data) throws -> Data {
        let other = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: publicKey)
        let secret = try privateKey.sharedSecretFromKeyAgreement(with: other)
        return secret.withUnsafeBytes { Data($0) }
    }

    struct SessionKeys: Equatable {
        let phoneToDesk: Data
        let deskToPhone: Data
    }

    /// HKDF-SHA256(ikm = staticShared ‖ ephemeralShared, salt = phoneNonce ‖ deskNonce,
    /// info = "hop-link-v1", L = 64). First half phone→desk, second half desk→phone.
    static func deriveSession(staticShared: Data, ephemeralShared: Data, phoneNonce: Data, deskNonce: Data) -> SessionKeys {
        let okm = HKDF<SHA256>.deriveKey(
            inputKeyMaterial: SymmetricKey(data: staticShared + ephemeralShared),
            salt: phoneNonce + deskNonce,
            info: linkInfo,
            outputByteCount: 64
        ).withUnsafeBytes { Data($0) }
        return SessionKeys(phoneToDesk: Data(okm.prefix(32)), deskToPhone: Data(okm.suffix(32)))
    }

    private static func pairingMAC(code: String, label: Data, parts: [Data]) -> Data {
        var mac = HMAC<SHA256>(key: SymmetricKey(data: Data(code.utf8)))
        mac.update(data: label)
        for part in parts { mac.update(data: part) }
        return Data(mac.finalize())
    }

    static func phoneProof(code: String, phonePub: Data, phoneEph: Data, phoneNonce: Data, deskPub: Data) -> Data {
        pairingMAC(code: code, label: phoneProofLabel, parts: [phonePub, phoneEph, phoneNonce, deskPub])
    }

    static func deskConfirm(code: String, deskPub: Data, deskEph: Data, deskNonce: Data, phonePub: Data) -> Data {
        pairingMAC(code: code, label: deskConfirmLabel, parts: [deskPub, deskEph, deskNonce, phonePub])
    }

    static func constantTimeEqual(_ a: Data, _ b: Data) -> Bool {
        guard a.count == b.count else { return false }
        var diff: UInt8 = 0
        for (x, y) in zip(a, b) { diff |= x ^ y }
        return diff == 0
    }

    /// 4 zero bytes followed by the big-endian message counter.
    static func nonce(_ counter: UInt64) -> ChaChaPoly.Nonce {
        var bytes = Data(count: 4)
        withUnsafeBytes(of: counter.bigEndian) { bytes.append(contentsOf: $0) }
        return try! ChaChaPoly.Nonce(data: bytes)
    }
}

enum LinkCryptoError: Error {
    case truncated
}

/// Seals outgoing frames. Output is ciphertext ‖ 16-byte tag.
struct LinkSealer {
    private let key: SymmetricKey
    private(set) var counter: UInt64 = 0

    init(key: Data) {
        self.key = SymmetricKey(data: key)
    }

    mutating func seal(_ plaintext: Data) throws -> Data {
        let box = try ChaChaPoly.seal(plaintext, using: key, nonce: LinkCrypto.nonce(counter))
        counter += 1
        return box.ciphertext + box.tag
    }
}

/// Opens incoming frames in order; a replayed or reordered frame fails.
struct LinkOpener {
    private let key: SymmetricKey
    private(set) var counter: UInt64 = 0

    init(key: Data) {
        self.key = SymmetricKey(data: key)
    }

    mutating func open(_ sealed: Data) throws -> Data {
        guard sealed.count >= 16 else { throw LinkCryptoError.truncated }
        let box = try ChaChaPoly.SealedBox(
            nonce: LinkCrypto.nonce(counter),
            ciphertext: sealed.prefix(sealed.count - 16),
            tag: sealed.suffix(16)
        )
        let plain = try ChaChaPoly.open(box, using: key)
        counter += 1
        return plain
    }
}
