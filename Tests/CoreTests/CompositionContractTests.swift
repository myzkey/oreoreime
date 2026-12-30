import Testing
import Domain
import Infrastructure

@Suite("入力・正規化の契約") struct CompositionContractTests {
    @Test(arguments: [
        ("a", "あ"), ("aiueo", "あいうえお"), ("soshiki", "そしき"),
        ("kya", "きゃ"), ("shu", "しゅ"), ("cho", "ちょ"),
        ("gakkou", "がっこう"), ("kitte", "きって"), ("zasshi", "ざっし"),
        ("konnichiha", "こんにちは"), ("konnya", "こんにゃ"), ("nna", "んな"),
        ("nni", "んに"), ("nnu", "んぬ"), ("nne", "んね"), ("nno", "んの"),
        ("nihon", "にほん"), ("nn", "ん"), ("xtsu", "っ"), ("xya", "ゃ"),
        ("ma-ji", "まーじ"), ("su-pa-", "すーぱー"), ("ko-hi-", "こーひー"),
        ("ra-men", "らーめん"),
        ("kan'i", "かんい"), ("shin'you", "しんよう"), ("n'a", "んあ"),
        ("soshiki,nihon.", "そしき、にほん。"), ("n,", "ん、"), ("n.", "ん。"),
        ("?", "？"), ("nihon?", "にほん？"), ("n?", "ん？"), ("？", "？"),
        ("'", "'"), ("a'i", "あ'い"), ("KYA", "KYA")
    ]) func romanCorpus(input: String, expected: String) {
        var incremental = RomanComposer(), batch = RomanComposer()
        for character in input { incremental.insert(String(character)) }
        batch.insert(input)
        #expect(incremental.committedText == expected)
        #expect(batch.committedText == expected)
        #expect(incremental.cursorUTF16 == incremental.text.utf16.count)
        #expect(incremental.typedText == input && batch.typedText == input)
    }

    @Test(arguments: [("sha", "し", "si"), ("nna", "ん", "nn"), ("kitte", "きっ", "kit")])
    func typedKeysFollowDeletion(input: String, remaining: String, keys: String) {
        var composer = RomanComposer()
        composer.insert(input); composer.deleteBackward()
        #expect(composer.text == remaining && composer.typedText == keys)
    }

    @Test(arguments: [(4, "にいく", "niiku"), (0, "きょうににいく", "kyouniniiku"), (1, "ょうににいく", "lyouniniiku"), (99, "", "")])
    func confirmedBeginningIsRemoved(count: Int, remaining: String, keys: String) {
        var composer = RomanComposer()
        composer.insert("kyouniniiku"); composer.removeFirst(count)
        #expect(composer.text == remaining && composer.cursorUTF16 == remaining.count)
        #expect(composer.typedText == keys)
        composer.insert("ne"); #expect(composer.text == remaining + "ね")
    }

    @Test func typedKeysStayConsistentUnderArbitraryEditing() {
        var generator = SystemRandomNumberGenerator()
        for _ in 0..<2_000 {
            var composer = RomanComposer()
            for _ in 0..<24 {
                switch Int.random(in: 0..<8, using: &generator) {
                case 0: composer.deleteBackward()
                case 1: composer.move(-1)
                case 2: composer.move(1)
                default:
                    let key = String("aiueonnkstyhx'-".randomElement(using: &generator)!)
                    composer.insert(key)
                }
            }
            #expect(composer.typedText.isEmpty == composer.text.isEmpty)
            composer.move(-100); composer.move(100)
            for _ in 0..<200 { composer.deleteBackward() }
            #expect(composer.text.isEmpty && composer.typedText.isEmpty)
        }
    }

    @Test func pendingConsonantAndClearDoNotLeakIntoNextComposition() {
        var composer = RomanComposer()
        composer.insert("n")
        #expect(composer.text == "n")
        #expect(composer.committedText == "ん")
        composer.clear(); composer.insert("nn"); composer.clear(); composer.insert("i")
        #expect(composer.text == "い")
        composer.clear(); composer.deleteBackward(); composer.move(-100)
        #expect(composer.text.isEmpty && composer.cursorUTF16 == 0)
        composer.insert("k"); #expect(composer.committedText == "k")
    }

    @Test func middleEditingAndCursorClamping() {
        var composer = RomanComposer()
        composer.insert("soshiki"); composer.move(-100); composer.deleteBackward()
        #expect(composer.text == "そしき" && composer.cursorUTF16 == 0)
        composer.move(1); composer.insert("ma-")
        #expect(composer.text == "そまーしき" && composer.cursorUTF16 == 3)
        composer.move(100); composer.deleteBackward()
        #expect(composer.text == "そまーし" && composer.cursorUTF16 == 4)
    }

    @Test func syllableSeparatorSurvivesMiddleEditingAndDeletion() {
        var composer = RomanComposer()
        composer.insert("kai"); composer.move(-1); composer.insert("n'")
        #expect(composer.text == "かんい" && composer.cursorUTF16 == 2)
        composer.deleteBackward()
        #expect(composer.text == "かい" && composer.cursorUTF16 == 1)
        composer.insert("n'a")
        #expect(composer.text == "かんあい" && composer.cursorUTF16 == 3)
        composer.clear(); composer.insert("nn"); composer.insert("'"); composer.insert("i")
        #expect(composer.text == "ん'い")
    }

    @Test(arguments: [("ガ", "が"), ("か\u{3099}", "が"), ("マージ", "まーじ"),
                      ("ーアーー", "ーあーー"), ("コーヒー", "こーひー"), ("ﾃﾞｰﾀ", "でーた")])
    func normalizedReadings(input: String, expected: String) throws {
        let value = try testKey("固定表記", reading: input)
        #expect(value.reading == expected)
        #expect(try testKey(value.surface, reading: value.reading) == value)
    }

    @Test(arguments: [("", "表記"), ("よみ", ""), ("", "")])
    func rejectsEmptyKey(reading: String, surface: String) {
        #expect(throws: ValidationError.self) { try CandidateKey(reading: reading, surface: surface) }
    }

    @Test func graphemeBoundaryAndUTF16Offsets() {
        var buffer = CompositionBuffer()
        buffer.insert("あ👨‍👩‍👧‍👦か\u{3099}")
        buffer.move(-1)
        #expect(buffer.cursor == 2 && buffer.utf16Cursor == 12)
        buffer.deleteBackward()
        #expect(buffer.text == "あか\u{3099}" && buffer.utf16Cursor == 1)
        buffer.move(100); buffer.deleteBackward()
        #expect(buffer.text == "あ")
        buffer.move(-100); buffer.deleteBackward(); buffer.insert("😀")
        #expect(buffer.text == "😀あ" && buffer.utf16Cursor == 2)
        buffer.clear(); #expect(buffer.text.isEmpty && buffer.cursor == 0 && buffer.utf16Cursor == 0)
    }
}
