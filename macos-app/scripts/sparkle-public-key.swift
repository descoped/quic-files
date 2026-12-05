// Prints the public half of a Sparkle update key, from a file holding its private half as Sparkle's
// `generate_keys -x` writes it (base64). The release script compares it with the app's SPARKLE_PUBLIC_KEY
// on a machine whose keychain does not hold the key, so a release is never signed with a key that
// installed copies would refuse.
//
// Sparkle has written the private half as the 32-byte seed, and in older versions as the 64-byte secret
// (seed, then public key) with or without the public key after it: the seed comes first in each.
//
// Usage: swift sparkle-public-key.swift <private-key-file>
import CryptoKit
import Foundation

let arguments = CommandLine.arguments
guard arguments.count == 2,
      let text = try? String(contentsOfFile: arguments[1], encoding: .utf8),
      let key = Data(base64Encoded: text.trimmingCharacters(in: .whitespacesAndNewlines)),
      [32, 64, 96].contains(key.count),
      let signing = try? Curve25519.Signing.PrivateKey(rawRepresentation: key.prefix(32))
else {
    FileHandle.standardError.write(Data("usage: sparkle-public-key.swift <private-key-file> (base64, as generate_keys -x writes it)\n".utf8))
    exit(1)
}
print(signing.publicKey.rawRepresentation.base64EncodedString())
