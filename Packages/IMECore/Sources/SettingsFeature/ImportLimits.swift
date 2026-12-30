import Foundation
import Domain

/// What a word may be, and how many there may be. A file may be damaged or made
/// to do harm, so everything is counted before it is kept. Words typed in the
/// settings are held to the same, so that each of them survives a backup.
public enum ImportLimits {
    public static let readingCharacters = 256, surfaceCharacters = 10_000, annotationCharacters = 10_000
    /// Columns of a table, and characters of one field of it.
    public static let columns = 100, fieldCharacters = 100_000
    /// Words of the whole dictionary, with those already there.
    public static let dictionaryWords = 100_000
    /// Records of a backup.
    public static let rules = 100_000, choices = 1_000_000

    /// Why the word cannot be used. One visible character can hide thousands of
    /// combining marks, so the scalars are counted.
    static func problem(reading: String, surface: String, annotation: String) -> String? {
        if reading.count > readingCharacters || reading.unicodeScalars.count > readingCharacters * 4 { return "読みが\(readingCharacters)文字を超えています" }
        if surface.unicodeScalars.count > surfaceCharacters { return "表記が\(surfaceCharacters.formatted())文字を超えています" }
        if annotation.unicodeScalars.count > annotationCharacters { return "注釈が\(annotationCharacters.formatted())文字を超えています" }
        if reading.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) { return "使用できない制御文字が含まれています" }
        // A line may be broken on purpose. Anything else could work the program
        // that the word is typed into, such as a terminal.
        let refused = CharacterSet.controlCharacters.subtracting(CharacterSet(charactersIn: "\n\r\t"))
        if (surface.unicodeScalars + annotation.unicodeScalars).contains(where: { $0.properties.generalCategory == .control && refused.contains($0) }) {
            return "使用できない制御文字が含まれています"
        }
        return nil
    }
    /// What the word does that cannot be seen in a list. It is still allowed.
    static func caution(_ surface: String) -> String? {
        let scalars = surface.unicodeScalars
        if scalars.contains(where: { $0 == "\n" || $0 == "\r" }) { return "改行を含みます。入力先によっては、そこまでが送信・実行されます" }
        // Marks that turn the direction of writing, and marks without any width.
        // Emoji are joined with some of the latter.
        let turning = scalars.contains { (0x202A...0x202E).contains($0.value) || (0x2066...0x2069).contains($0.value) || [0x200E, 0x200F, 0x061C].contains($0.value) }
        let emoji = scalars.contains { $0.properties.isEmoji && !$0.isASCII }
        let unseen = scalars.contains { [0x200B, 0x2060, 0xFEFF, 0x00AD].contains($0.value) || (0xE0000...0xE007F).contains($0.value) && !emoji || [0x200C, 0x200D].contains($0.value) && !emoji }
        return turning || unseen ? "見えない文字を含みます。見た目と違う文字が入力されます" : nil
    }
}
