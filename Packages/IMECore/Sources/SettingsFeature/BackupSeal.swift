import Foundation
#if canImport(CryptoKit) && canImport(CommonCrypto)
import CryptoKit
import CommonCrypto
#endif

/// A backup locked with a passphrase: AES-256-GCM, with a key made from the
/// passphrase by PBKDF2-HMAC-SHA256 and a salt of its own. The passphrase and the
/// key are kept nowhere. See docs/storage-protection.md.
public enum BackupSeal {
    static let format = "OreoreIME encrypted backup", version = 1
    static let kdf = "PBKDF2-HMAC-SHA256", cipher = "AES-256-GCM"
    /// About 0.1 seconds on an Apple silicon Mac, once for writing and once for reading.
    public static let iterations = 600_000
    public static let minimumPassphrase = 8
    /// A file may not make the Mac work for minutes before it is refused.
    static let maximumIterations = 10_000_000

    public static var available: Bool {
        #if canImport(CryptoKit) && canImport(CommonCrypto)
        true
        #else
        false
        #endif
    }

    struct Envelope: Codable {
        let format: String, version: Int, kdf: String, iterations: Int, salt: String, cipher: String
        /// Nonce, ciphertext and tag together.
        let sealed: String
        /// Everything but the sealed part is bound to it, so none of it can be changed.
        var authenticated: Data { Data([format, String(version), kdf, String(iterations), salt, cipher].joined(separator: "\n").utf8) }
    }
    private struct Header: Decodable { let format: String }

    public static func isSealed(_ data: Data) -> Bool {
        (try? JSONDecoder().decode(Header.self, from: data))?.format == format
    }

    public static func seal(_ plain: Data, passphrase: String, iterations: Int = iterations) throws -> Data {
        #if canImport(CryptoKit) && canImport(CommonCrypto)
        guard passphrase.count >= minimumPassphrase else { throw BackupError.shortPassphrase }
        let salt = SymmetricKey(size: .bits128).withUnsafeBytes { Data($0) }
        let envelope = Envelope(format: format, version: version, kdf: kdf, iterations: iterations, salt: salt.base64EncodedString(), cipher: cipher, sealed: "")
        let key = try derive(passphrase, salt: salt, iterations: iterations)
        let box = try AES.GCM.seal(plain, using: key, authenticating: envelope.authenticated)
        guard let combined = box.combined else { throw BackupError.encryptionUnavailable }
        let result = Envelope(format: format, version: version, kdf: kdf, iterations: iterations, salt: envelope.salt, cipher: cipher, sealed: combined.base64EncodedString())
        let encoder = JSONEncoder(); encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return try encoder.encode(result)
        #else
        throw BackupError.encryptionUnavailable
        #endif
    }

    public static func open(_ data: Data, passphrase: String) throws -> Data {
        guard data.count <= Backup.maximumBytes * 2 else { throw BackupError.tooLarge }
        guard let envelope = try? JSONDecoder().decode(Envelope.self, from: data), envelope.format == format else { throw BackupError.notABackup }
        guard envelope.version == version else { throw envelope.version > version ? BackupError.newerVersion : .notABackup }
        guard envelope.kdf == kdf, envelope.cipher == cipher, (1...maximumIterations).contains(envelope.iterations),
              let salt = Data(base64Encoded: envelope.salt), salt.count >= 16,
              let sealed = Data(base64Encoded: envelope.sealed) else { throw BackupError.notABackup }
        guard !passphrase.isEmpty else { throw BackupError.wrongPassphrase }
        #if canImport(CryptoKit) && canImport(CommonCrypto)
        let key = try derive(passphrase, salt: salt, iterations: envelope.iterations)
        do { return try AES.GCM.open(AES.GCM.SealedBox(combined: sealed), using: key, authenticating: envelope.authenticated) }
        catch { throw BackupError.wrongPassphrase }
        #else
        throw BackupError.encryptionUnavailable
        #endif
    }

    #if canImport(CryptoKit) && canImport(CommonCrypto)
    private static func derive(_ passphrase: String, salt: Data, iterations: Int) throws -> SymmetricKey {
        // The same passphrase typed another way still opens the file.
        let secret = Array(passphrase.precomposedStringWithCanonicalMapping.utf8)
        var key = [UInt8](repeating: 0, count: 32)
        defer { key.withUnsafeMutableBytes { $0.initializeMemory(as: UInt8.self, repeating: 0) } }
        let status = salt.withUnsafeBytes { saltBytes in
            secret.withUnsafeBufferPointer { secretBytes in
                secretBytes.withMemoryRebound(to: CChar.self) { text in
                    CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), text.baseAddress, text.count,
                                         saltBytes.bindMemory(to: UInt8.self).baseAddress, salt.count,
                                         CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), UInt32(iterations), &key, key.count)
                }
            }
        }
        guard status == kCCSuccess else { throw BackupError.encryptionUnavailable }
        return SymmetricKey(data: key)
    }
    #endif
}
