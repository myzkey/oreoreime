import Foundation

/// Looks of the candidate panel chosen in Settings and read on each display.
public struct CandidateAppearance: Equatable, Sendable {
    public static let transparencyKey = "CandidatePanelTransparency"
    public static let animationKey = "CandidatePanelAnimationEnabled"
    public static let horizontalKey = "CandidatePanelHorizontal"
    public static let defaultTransparency = 1.0
    /// 0 is a solid background; 1 shows the bare system glass.
    public let transparency: Double
    public let animates: Bool
    /// Candidates side by side instead of one below another.
    public let horizontal: Bool
    public init(transparency: Double = defaultTransparency, animates: Bool = true, horizontal: Bool = false) {
        self.transparency = transparency.isFinite ? min(1, max(0, transparency)) : Self.defaultTransparency
        self.animates = animates; self.horizontal = horizontal
    }
    public init(preferences: UserDefaults) {
        self.init(transparency: preferences.object(forKey: Self.transparencyKey) as? Double ?? Self.defaultTransparency,
                  animates: preferences.object(forKey: Self.animationKey) as? Bool ?? true,
                  horizontal: preferences.object(forKey: Self.horizontalKey) as? Bool ?? false)
    }
}
