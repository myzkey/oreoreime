import Foundation

/// Copies only the application bundle, never the personal SQLite database.
/// The actor serializes explicit restart and normal-quit requests.
public actor UpdateBackup {
    public static let shared = UpdateBackup()
    private var completed: [URL: URL] = [:]
    private var waiting: [URL: [CheckedContinuation<URL, Error>]] = [:]
    public func create(app: URL, directory: URL) async throws -> URL {
        guard FileManager.default.fileExists(atPath: app.appendingPathComponent("Contents/Info.plist").path) else { throw CocoaError(.fileNoSuchFile) }
        if let result = completed[app], FileManager.default.fileExists(atPath: result.path) { return result }
        if waiting[app] != nil {
            return try await withCheckedThrowingContinuation { waiting[app, default: []].append($0) }
        }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        waiting[app] = []
        let result = directory.appendingPathComponent("OreoreIME-\(UUID().uuidString).zip")
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        process.arguments = ["-c", "-k", "--sequesterRsrc", "--keepParent", app.path, result.path]
        process.standardOutput = FileHandle.nullDevice; process.standardError = FileHandle.nullDevice
        do {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                process.terminationHandler = { child in
                    if child.terminationStatus == 0 { continuation.resume() }
                    else { continuation.resume(throwing: CocoaError(.fileWriteUnknown)) }
                }
                do { try process.run() } catch { continuation.resume(throwing: error) }
            }
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: result.path)
            completed[app] = result
            waiting.removeValue(forKey: app)?.forEach { $0.resume(returning: result) }
            return result
        } catch {
            try? FileManager.default.removeItem(at: result)
            waiting.removeValue(forKey: app)?.forEach { $0.resume(throwing: error) }
            throw error
        }
    }
}
