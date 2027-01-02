import Foundation

/// Looks of the candidate panel chosen in Settings and read on each display.
public struct CandidateAppearance: Equatable, Sendable {
    public static let transparencyKey = Preferences.panelTransparency.key
    public static let animationKey = Preferences.panelAnimation.key
    public static let horizontalKey = Preferences.panelHorizontal.key
    public static let marksRegisteredKey = Preferences.panelMarksRegistered.key
    public static let defaultTransparency = Preferences.panelTransparency.defaultValue
    /// 0 is a solid background; 1 shows the bare system glass.
    public let transparency: Double
    public let animates: Bool
    /// Candidates side by side instead of one below another.
    public let horizontal: Bool
    /// Words from the user dictionary carry a mark and their annotation.
    public let marksRegistered: Bool
    public init(transparency: Double = defaultTransparency, animates: Bool = true, horizontal: Bool = false, marksRegistered: Bool = true) {
        self.transparency = transparency.isFinite ? min(1, max(0, transparency)) : Self.defaultTransparency
        self.animates = animates; self.horizontal = horizontal; self.marksRegistered = marksRegistered
    }
    public init(preferences: UserDefaults) {
        self.init(transparency: preferences.object(forKey: Self.transparencyKey) as? Double ?? Self.defaultTransparency,
                  animates: Preferences.panelAnimation.value(in: preferences),
                  horizontal: Preferences.panelHorizontal.value(in: preferences),
                  marksRegistered: Preferences.panelMarksRegistered.value(in: preferences))
    }
}
