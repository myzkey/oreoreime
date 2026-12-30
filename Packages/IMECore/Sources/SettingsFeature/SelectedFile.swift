import Foundation

/// A file that the user has just chosen.
enum SelectedFile {
    /// The beginning of the file, one byte more than `limit` at most, so that
    /// the caller can tell when it is too large.
    static func read(_ url: URL, limit: Int) throws -> Data {
        #if canImport(Darwin)
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        #endif
        // Anything else, such as a pipe, may never end or never begin.
        guard try FileManager.default.attributesOfItem(atPath: url.resolvingSymlinksInPath().path)[.type] as? FileAttributeType == .typeRegular else { throw DictionaryImportError.notAFile }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        return try file.read(upToCount: limit + 1) ?? Data()
    }
}

/// A file that only its owner can read, written in full or not at all.
enum PrivateFile {
    struct Unprotected: Error {}
    static func write(_ data: Data, to url: URL) throws {
        let manager = FileManager.default
        #if canImport(Darwin)
        let access = url.startAccessingSecurityScopedResource()
        defer { if access { url.stopAccessingSecurityScopedResource() } }
        #endif
        // Made for the owner before anything is in it, and moved into place only when whole.
        let partial = url.deletingLastPathComponent().appendingPathComponent(".\(url.lastPathComponent).\(UUID().uuidString).partial")
        guard manager.createFile(atPath: partial.path, contents: nil, attributes: [.posixPermissions: 0o600]) else { throw CocoaError(.fileWriteUnknown) }
        do {
            try protect(partial)
            let file = try FileHandle(forWritingTo: partial)
            do { try file.write(contentsOf: data); try file.synchronize(); try file.close() } catch { try? file.close(); throw error }
            if manager.fileExists(atPath: url.path) { _ = try manager.replaceItemAt(url, withItemAt: partial) }
            else { try manager.moveItem(at: partial, to: url) }
        } catch { try? manager.removeItem(at: partial); throw error }
        try protect(url)
    }
    /// Sets the permissions and reads them back, so that a failure is not passed over.
    static func protect(_ url: URL) throws {
        #if os(Windows)
        guard FileManager.default.fileExists(atPath: url.path) else { throw Unprotected() }
        #else
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        let mode = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? NSNumber
        guard let mode, mode.intValue & 0o077 == 0 else { throw Unprotected() }
        #endif
    }
}
