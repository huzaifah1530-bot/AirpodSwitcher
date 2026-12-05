import CryptoKit
import Foundation
import Security

/// The PC this iPhone is paired with.
struct DeskPairing: Codable, Equatable {
    let deskId: String
    var name: String
    let deskPub: Data
    /// Last address the PC advertised, used when Bonjour isn't available.
    var host: String?
    var port: UInt16?
}

/// Keychain-backed storage. Items are readable after first unlock so
/// Shortcuts and Siri can switch while the phone is locked.
enum PairingStore {
    private static let service = "com.huzaifah.hop.link"
    private static let identityAccount = "identity"
    private static let deskAccount = "desk"

    private struct StoredIdentity: Codable {
        let deviceId: String
        let key: Data
    }

    static func identity() -> PhoneIdentity {
        if let data = read(identityAccount),
           let stored = try? JSONDecoder().decode(StoredIdentity.self, from: data),
           let key = try? Curve25519.KeyAgreement.PrivateKey(rawRepresentation: stored.key) {
            return PhoneIdentity(deviceId: stored.deviceId, key: key)
        }
        let identity = PhoneIdentity(deviceId: UUID().uuidString, key: Curve25519.KeyAgreement.PrivateKey())
        let stored = StoredIdentity(deviceId: identity.deviceId, key: identity.key.rawRepresentation)
        if let data = try? JSONEncoder().encode(stored) { write(identityAccount, data) }
        return identity
    }

    static func desk() -> DeskPairing? {
        read(deskAccount).flatMap { try? JSONDecoder().decode(DeskPairing.self, from: $0) }
    }

    static func save(_ desk: DeskPairing) {
        if let data = try? JSONEncoder().encode(desk) { write(deskAccount, data) }
    }

    static func forgetDesk() {
        delete(deskAccount)
    }

    // MARK: Keychain

    private static func query(_ account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }

    private static func read(_ account: String) -> Data? {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &result) == errSecSuccess else { return nil }
        return result as? Data
    }

    private static func write(_ account: String, _ data: Data) {
        let attributes: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        let status = SecItemUpdate(query(account) as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            var add = query(account)
            add.merge(attributes) { $1 }
            SecItemAdd(add as CFDictionary, nil)
        }
    }

    private static func delete(_ account: String) {
        SecItemDelete(query(account) as CFDictionary)
    }
}
