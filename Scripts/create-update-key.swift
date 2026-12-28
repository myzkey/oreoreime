import Foundation
import CryptoKit
import Darwin
func fail(_ message: String) -> Never { fputs(message + "\n", stderr); exit(1) }

// Creates a standard Ed25519 seed in Sparkle's supported file format. The
// private material is never printed, bundled, or written into the repository.
let directory = CommandLine.arguments.count > 1 ? URL(fileURLWithPath: CommandLine.arguments[1]) : FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config/oreoreime/updates")
try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
let secretURL = directory.appendingPathComponent("ed25519.private")
let key: Curve25519.Signing.PrivateKey
if FileManager.default.fileExists(atPath: secretURL.path) {
    let attributes = try FileManager.default.attributesOfItem(atPath: secretURL.path)
    guard attributes[.type] as? FileAttributeType == .typeRegular,
          (attributes[.posixPermissions] as? Int ?? 0) & 0o077 == 0,
          let data = Data(base64Encoded: try String(contentsOf: secretURL, encoding: .utf8)) else { fail("Signing key must be a private regular file") }
    key = try Curve25519.Signing.PrivateKey(rawRepresentation: data)
} else {
    key = Curve25519.Signing.PrivateKey()
    let fd = open(secretURL.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    guard fd >= 0 else { fail("Cannot create signing key") }
    let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
    try file.write(contentsOf: Data(key.rawRepresentation.base64EncodedString().utf8)); try file.close()
}
let publicURL = directory.appendingPathComponent("ed25519.public")
try key.publicKey.rawRepresentation.base64EncodedString().write(to: publicURL, atomically: true, encoding: .utf8)
print("Update signing key is ready. Public key file: \(publicURL.path)")
