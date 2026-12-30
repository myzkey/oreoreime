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
