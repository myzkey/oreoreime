import Foundation
import CryptoKit
import Darwin
func fail(_ message: String) -> Never { fputs(message + "\n", stderr); exit(1) }

guard CommandLine.arguments.count == 3 else { fail("Usage: verify-update-key.swift PRIVATE_FILE PUBLIC_KEY") }
let path = CommandLine.arguments[1]
let attributes = try FileManager.default.attributesOfItem(atPath: path)
guard attributes[.type] as? FileAttributeType == .typeRegular,
      (attributes[.posixPermissions] as? Int ?? 0) & 0o077 == 0,
      let seed = Data(base64Encoded: try String(contentsOfFile: path, encoding: .utf8)), seed.count == 32,
      let expected = Data(base64Encoded: CommandLine.arguments[2]), expected.count == 32 else { fail("Invalid key file or permissions") }
let key = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
guard key.publicKey.rawRepresentation == expected else { fail("Signing key does not match the application public key") }
print("Signing key matches the application public key")
