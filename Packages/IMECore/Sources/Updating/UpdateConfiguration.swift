import Foundation

public struct UpdateConfiguration: Sendable {
    public let enabled: Bool
    public let feed: URL?
    public let publicKey: String?
    public init(info: [String: Any]) {
        enabled = info["OreoreIMEUpdatesEnabled"] as? Bool == true
        feed = (info["SUFeedURL"] as? String).flatMap(URL.init(string:))
        publicKey = info["SUPublicEDKey"] as? String
        infoRequiresVerification = ["SUVerifyUpdateBeforeExtraction", "SURequireSignedFeed", "SURequireFeedBundleIdentifier", "SUAutomaticallyUpdate"]
            .allSatisfy { info[$0] as? Bool == true } && info["SUEnableSystemProfiling"] as? Bool != true
    }
    public var isValid: Bool {
        guard enabled,
              infoRequiresVerification,
              let feed, feed.scheme == "https", feed.host?.isEmpty == false,
              feed.user == nil, feed.password == nil, feed.fragment == nil,
              let publicKey, Data(base64Encoded: publicKey)?.count == 32 else { return false }
        return true
    }
    private let infoRequiresVerification: Bool
    public static func isInstalled(_ url: URL, home: URL = FileManager.default.homeDirectoryForCurrentUser) -> Bool {
        let path = url.standardizedFileURL.resolvingSymlinksInPath().path
        return [home.appendingPathComponent("Library/Input Methods/OreoreIME.app").path,
                "/Library/Input Methods/OreoreIME.app"].contains(path)
    }
}
