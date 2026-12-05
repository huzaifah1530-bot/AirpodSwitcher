// Verifies ios/Hop/Hop/Link/LinkCrypto.swift against the vectors the Rust
// listener generated (desktop/interop/kat.json). Run by .github/workflows/link-interop.yml:
//
//   swiftc ios/Hop/Hop/Link/LinkCrypto.swift desktop/interop/check.swift -o check
//   ./check desktop/interop/kat.json

import CryptoKit
import Foundation

struct Frame: Decodable {
    let direction: String
    let counter: UInt64
    let plain: String
    let sealed: String
}

struct Vectors: Decodable {
    let code: String
    let phoneSecret, phonePub, phoneEphSecret, phoneEphPub: String
    let deskSecret, deskPub, deskEphSecret, deskEphPub: String
    let phoneNonce, deskNonce: String
    let staticShared, ephemeralShared: String
    let phoneToDesk, deskToPhone: String
    let phoneProof, deskConfirm: String
    let frames: [Frame]
}

func hex(_ s: String) -> Data {
    var data = Data()
    var index = s.startIndex
    while index < s.endIndex {
        let next = s.index(index, offsetBy: 2)
        data.append(UInt8(s[index..<next], radix: 16)!)
        index = next
    }
    return data
}

func hex(_ d: Data) -> String { d.map { String(format: "%02x", $0) }.joined() }

var failures = 0
func check(_ name: String, _ got: Data, _ want: String) {
    if hex(got) == want {
        print("ok    \(name)")
    } else {
        failures += 1
        print("FAIL  \(name)\n      got  \(hex(got))\n      want \(want)")
    }
}

let path = CommandLine.arguments.dropFirst().first ?? "desktop/interop/kat.json"
let v = try JSONDecoder().decode(Vectors.self, from: Data(contentsOf: URL(fileURLWithPath: path)))

let phone = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: hex(v.phoneSecret))
let phoneEph = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: hex(v.phoneEphSecret))
let desk = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: hex(v.deskSecret))
let deskEph = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: hex(v.deskEphSecret))

check("phone public key", phone.publicKey.rawRepresentation, v.phonePub)
check("phone ephemeral key", phoneEph.publicKey.rawRepresentation, v.phoneEphPub)
check("desk public key", desk.publicKey.rawRepresentation, v.deskPub)
check("desk ephemeral key", deskEph.publicKey.rawRepresentation, v.deskEphPub)

let staticShared = try LinkCrypto.agree(phone, with: hex(v.deskPub))
let ephemeralShared = try LinkCrypto.agree(phoneEph, with: hex(v.deskEphPub))
check("static shared secret", staticShared, v.staticShared)
check("ephemeral shared secret", ephemeralShared, v.ephemeralShared)

let keys = LinkCrypto.deriveSession(
    staticShared: staticShared,
    ephemeralShared: ephemeralShared,
    phoneNonce: hex(v.phoneNonce),
    deskNonce: hex(v.deskNonce)
)
check("phone→desk key", keys.phoneToDesk, v.phoneToDesk)
check("desk→phone key", keys.deskToPhone, v.deskToPhone)

check("pairing proof", LinkCrypto.phoneProof(
    code: v.code, phonePub: hex(v.phonePub), phoneEph: hex(v.phoneEphPub),
    phoneNonce: hex(v.phoneNonce), deskPub: hex(v.deskPub)
), v.phoneProof)
check("desk confirmation", LinkCrypto.deskConfirm(
    code: v.code, deskPub: hex(v.deskPub), deskEph: hex(v.deskEphPub),
    deskNonce: hex(v.deskNonce), phonePub: hex(v.phonePub)
), v.deskConfirm)

var sealer = LinkSealer(key: keys.phoneToDesk)
for frame in v.frames where frame.direction == "phoneToDesk" {
    check("seal phone frame \(frame.counter)", try sealer.seal(Data(frame.plain.utf8)), frame.sealed)
}
var opener = LinkOpener(key: keys.deskToPhone)
for frame in v.frames where frame.direction == "deskToPhone" {
    let plain = try opener.open(hex(frame.sealed))
    check("open desk frame \(frame.counter)", plain, hex(Data(frame.plain.utf8)))
}

if failures > 0 {
    print("\(failures) check(s) failed")
    exit(1)
}
print("All link crypto checks passed.")
