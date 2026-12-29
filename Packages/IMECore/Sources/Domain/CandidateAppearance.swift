import Foundation

/// Looks of the candidate panel chosen in Settings and read on each display.
public struct CandidateAppearance: Equatable, Sendable {
    public static let transparencyKey = "CandidatePanelTransparency"
    public static let animationKey = "CandidatePanelAnimationEnabled"
    public static let defaultTransparency = 1.0
    /// 0 is a solid background; 1 shows the bare system glass.
    public let transparency: Double
    public let animates: Bool
    public init(transparency: Double = defaultTransparency, animates: Bool = true) {
        self.transparency = transparency.isFinite ? min(1, max(0, transparency)) : Self.defaultTransparency
        self.animates = animates
    }
    public init(preferences: UserDefaults) {
        self.init(transparency: preferences.object(forKey: Self.transparencyKey) as? Double ?? Self.defaultTransparency,
                  animates: preferences.object(forKey: Self.animationKey) as? Bool ?? true)
    }
}
