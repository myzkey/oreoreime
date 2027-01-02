import Foundation

/// Where something went wrong that the input method carries on without.
public enum FailureStage: String, CaseIterable, Sendable {
    /// The saved data could not be opened; nothing is learned or saved this time.
    case storeOpen = "store.open"
    /// A confirmed word was not recorded for learning.
    case learningRecord = "learning.record"
    /// Taking back what a confirmation taught did not happen.
    case learningWithdraw = "learning.withdraw"
    /// Whether the application may be learned from could not be read.
    case learningPermission = "learning.permission"
    /// The candidates could not be made.
    case conversion = "conversion"
    /// The engine could not be started ahead of the first conversion.
    case enginePreparation = "engine.preparation"
}

/// Told about each failure that is otherwise only seen as something not
/// happening. It is given the error itself, which can hold what was typed: a
/// receiver keeps only what `FailureReport.line` makes of it.
public typealias FailureReporter = @Sendable (FailureStage, any Error) -> Void

public enum FailureReport {
    public static let ignore: FailureReporter = { _, _ in }
    /// A fixed sentence: the stage and the type of the error, never its
    /// description or anything it carries, which may be text, readings or candidates.
    public static func line(_ stage: FailureStage, _ error: any Error) -> String {
        "stage=\(stage.rawValue) error=\(String(reflecting: type(of: error)))"
    }
}
