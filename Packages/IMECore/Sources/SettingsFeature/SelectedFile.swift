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
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        return try file.read(upToCount: limit + 1) ?? Data()
    }
}
