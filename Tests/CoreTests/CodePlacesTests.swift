import Foundation
import Testing
@testable import Domain
import Application
import Infrastructure
@testable import Session

/// Where code stands, with synthetic text only. See docs/code-places.md.
@Suite("入力位置の判定", .timeLimit(.minutes(1))) struct CodePlacesTests {
    private func markdown(_ before: String, cut: Bool = false) -> CodePlaces.Place { CodePlaces.place(before: before, isCut: cut, syntax: .markdown) }
    private func source(_ before: String, cut: Bool = false) -> CodePlaces.Place { CodePlaces.place(before: before, isCut: cut, syntax: .source) }
    private func raw(_ before: String, _ typed: String, _ syntax: CodePlaces.Syntax = .markdown, cut: Bool = false) -> Bool {
        CodePlaces.judge(before: before, typed: typed, isCut: cut, syntax: syntax).keepsRaw(typed)
    }

    @Test func markdownTextAndItsCode() {
        #expect(markdown("") == .prose && markdown("本文です。\n次の行") == .prose)
        #expect(markdown("`a` と `b` のあと") == .prose)
        #expect(markdown("関数 `load") == .inlineCode && markdown("``a ` b") == .inlineCode && markdown("``a ` b``") == .prose)
        // Inline code ends with its line.
        #expect(markdown("`load\n") == .prose)
        #expect(markdown("```") == .fence && markdown("```ts") == .fence && markdown("   ~~~ python") == .fence)
        #expect(markdown("```\n") == .code && markdown("```\nlet x = 1\n") == .code && markdown("```swift\n// コメント") == .code)
        #expect(markdown("```\na\n``") == .fence && markdown("```\na\n```") == .fence && markdown("```\na\n```\n") == .prose)
        // A closing fence is at least as long as the opening one, of the same mark, with nothing after it.
        #expect(markdown("````\na\n```\n") == .code && markdown("```\na\n~~~\n") == .code && markdown("```\na\n``` x\n") == .code)
        #expect(markdown("~~~\na\n~~~~\n") == .prose)
        // Four spaces are not a fence, and a backtick fence has no backtick after it.
        #expect(markdown("    ```\n") == .prose && markdown("```a`b\n") == .prose)
    }
    @Test func scriptInAFenceIsToldLikeSource() {
        #expect(markdown("```ts\nconst a = 1; // メモ") == .lineComment)
        #expect(markdown("```JavaScript\nconst s = \"あ") == .string)
        #expect(markdown("```tsx\nreturn <p>本文") == .markup)
        #expect(markdown("```python\n# メモ") == .code && markdown("```\n// メモ") == .code)
        // The script starts after its fence: what came before is not read as script.
        #expect(markdown("it's `x`\n```js\n") == .code)
    }
    @Test func sourceCommentsStringsAndTemplates() {
        #expect(source("const a = 1") == .code && source("a = 1 // メモ") == .lineComment && source("a // メモ\nb") == .code)
        #expect(source("/* 説明") == .blockComment && source("/* 説明 */ x") == .code && source("/** \n * 説明\n * ") == .blockComment)
        #expect(source("f(\"あ") == .string && source("f('a\\'") == .string && source("f('a') + ") == .code)
        // A string left open ends with its line.
        #expect(source("f(\"abc\ng(") == .code)
        #expect(source("`合計 ") == .string && source("`合計 ${n") == .code && source("`${ {a: 1}.a } 件") == .string && source("`a`; b") == .code)
        #expect(source("`${ `${x") == .code && source("`${ `in ") == .string)
    }
    @Test func jsxTextTagsAndAttributes() {
        #expect(source("return <p>こんにちは") == .markup && source("const a = <div className=\"") == .string)
        #expect(source("return <div className=\"a\"") == .code && source("(<p>{count") == .code && source("(<p>{count} 件") == .markup)
        #expect(source("return <ul><li>一つ</li><li>") == .markup && source("return <ul><li>一つ</li></ul>;\n") == .code)
        #expect(source("return <><b>a</b></>") == .code && source("cond ? <br/> : ") == .code && source("() => <p>") == .markup)
        // Less than, and types, are not tags.
        #expect(source("if (a <b) { x") == .code && source("useState<string>(") == .code && source("let b = a < c") == .code)
    }
    @Test func keysThatCloseOrBeginCodeGoInAsTheyAre() {
        // Prose, then code that the key begins.
        #expect(!raw("本文 ", "a") && raw("本文 ", "`") && raw("```", "t") && raw("```ts\n", "c"))
        #expect(raw("`code", "`") && !raw("`code`", "a"))
        // The second slash that begins a comment, and what closes it.
        #expect(raw("a ", "/", .source) && raw("a /", "/", .source) && !raw("a // ", "m", .source))
        #expect(raw("/* 説明 ", "*", .source) && raw("/* 説明 *", "/", .source) && !raw("/* 説明 ", "k", .source))
        // Strings: the quotes that open and close them, `$` and `\`; Japanese inside.
        #expect(raw("f(", "\"", .source) && !raw("f(\"", "a", .source) && raw("f(\"abc", "\"", .source))
        #expect(raw("`合計 ", "$", .source) && raw("`合計 $", "{", .source) && raw("f(\"a", "\\", .source))
        // JSX: a tag that begins in text, and an expression.
        #expect(!raw("(<p>", "k", .source) && raw("(<p>本文", "<", .source) && raw("(<p>本文<", "/", .source) && raw("(<p>", "{", .source))
        #expect(!raw("<div alt=\"", "g", .source) && raw("<div alt=\"画像", "\"", .source))
    }
    @Test func unfinishedInputIsToldAsItStands() {
        #expect(markdown("```ts\nconst a = [1,") == .code && source("f(\"abc") == .string && source("/* 説明\n次の行") == .blockComment)
        #expect(source("return <p") == .code && source("return <p>a</") == .code && markdown("`") == .inlineCode)
    }
    /// What was read begins in the middle of something: only what it can tell counts.
    @Test func aCutTextIsToldOnlyWhereItCan() {
        #expect(markdown("```ts", cut: true) == .unknown && source("const a", cut: true) == .unknown)
        #expect(markdown("文の途中\n本文 `code", cut: true) == .inlineCode && markdown("途中\n```ts\nlet a", cut: true) == .code)
        // A fence without a language may be the end of one begun before.
        #expect(markdown("途中\n```\nlet a", cut: true) == .unknown)
        #expect(source("途中\nconst a = 1", cut: true) == .code)
        #expect(source("途中\n   説明 */\nconst a", cut: true) == .code && source("途中\n * 説明\n * ", cut: true) == .unknown)
        #expect(source("途中\nconst a = `x`", cut: true) == .unknown && source("途中\n<p>本文</p>", cut: true) == .unknown && source("途中\n本文</p>", cut: true) == .unknown)
    }
    @Test func onlyWordKeysContinueAPlace() {
        #expect(CodePlaces.continuesPlace("a") && CodePlaces.continuesPlace("Z") && CodePlaces.continuesPlace("7") && CodePlaces.continuesPlace("_"))
        #expect(!CodePlaces.continuesPlace("") && !CodePlaces.continuesPlace("`") && !CodePlaces.continuesPlace("/") && !CodePlaces.continuesPlace("あ"))
    }
    /// Adoption condition 5: the whole window in well under 5 ms in a release build.
    /// The test allows 50 ms so that a busy machine does not fail it.
    @Test func theWholeWindowIsQuick() {
        var text = "```tsx\n"
        while text.utf16.count < CodePlaces.readLimitUTF16 - 60 { text += "const a = `${b}`; /* c */ <p x=\"y\">{z}</p> // d\n" }
        let clock = ContinuousClock()
        var times: [Duration] = []
        for _ in 0..<21 { times.append(clock.measure { _ = CodePlaces.judge(before: text, typed: "a", isCut: false, syntax: .markdown) }) }
        let median = times.sorted()[10]
        #expect(text.utf16.count <= CodePlaces.readLimitUTF16 && median < .milliseconds(50), "\(median)")
    }
}

@Suite("入力位置に合わせた入力", .timeLimit(.minutes(1))) @MainActor struct CodePlaceSessionTests {
    /// The document is the application: a key that the session lets through is put in
    /// there as it is, and Return without a composition breaks the line.
    @MainActor final class Fixture {
        let client = DocumentClient(), presenter = TestPresenter(), store = SessionStore(), engine: ScriptedEngine
        var enabled = true, privately = false, profiles = ApplicationProfiles()
        private(set) var session: InputSession!
        init(_ text: String = "", syntax: ApplicationProfile.CodePlaceChoice? = nil) throws {
            engine = ScriptedEngine([try sessionCandidates(3)])
            client.document = NSMutableString(string: text); client.selection = NSRange(location: (text as NSString).length, length: 0)
            if let syntax { profiles = ApplicationProfiles(keeping: [ApplicationProfile(application: "test.document", codePlaces: syntax)]) }
            session = InputSession(composer: RomanComposer(), engine: engine, store: store, presenter: presenter, automaticSuggestionsEnabled: { false },
                                   privacy: { [unowned self] in PrivateInput(enabled: privately) }, profiles: { [unowned self] in profiles },
                                   codePlaces: { [unowned self] in enabled })
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, _ modifiers: KeyModifiers = [], text: String? = nil) async -> Bool {
            let handled = session.handle(InputKey(code, text: text, modifiers: modifiers), client: client); await session.waitForIdle()
            if !handled, modifiers.intersection([.command, .control, .option]).isEmpty {
                if code == 36 { client.insertText("\n") } else if let text { client.insertText(text) }
            }
            return handled
        }
        /// `⏎` is Return: it confirms what is typed, or else breaks the line.
        func write(_ keys: String) async {
            for key in keys {
                switch key {
                case "⏎": await press(36)
                case " ": await press(49, text: " ")
                default: await press(0, text: String(key))
                }
            }
        }
        var text: String { client.plain }
    }

    /// Adoption condition 2, in Markdown.
    @Test func markdownKeepsItsMarksAndItsJapanese() async throws {
        let h = try Fixture()
        await h.write("kore⏎⏎```ts⏎const x = [1];⏎// komento⏎⏎/* setsumei⏎ */⏎const s = \"aisatsu⏎\";⏎```⏎ato⏎ `code`namae⏎")
        #expect(h.text == "これ\n```ts\nconst x = [1];\n// こめんと\n/* せつめい */\nconst s = \"あいさつ\";\n```\nあと `code`なまえ", "\(h.text)")
    }
    @Test func aFenceOfAnotherLanguageIsAllCode() async throws {
        let h = try Fixture()
        await h.write("```python⏎# memo = [1]⏎```⏎memo⏎")
        #expect(h.text == "```python\n# memo = [1]\n```\nめも", "\(h.text)")
    }
    /// Adoption condition 2, with the application's text told as source.
    @Test func sourceKeepsCodeAndLetsJapaneseInCommentsStringsAndText() async throws {
        let h = try Fixture(syntax: .source)
        await h.write("const t = `goukei⏎ ${n}ikutsu⏎`;⏎return <p alt=\"gazou⏎\">{n}hontou⏎</p>;⏎")
        #expect(h.text == "const t = `ごうけい ${n}いくつ`;\nreturn <p alt=\"がぞう\">{n}ほんとう</p>;\n", "\(h.text)")
    }
    @Test func unfinishedInputKeepsItsMarks() async throws {
        let fence = try Fixture("```ts\nlet a = [1,"); await fence.write("2]")
        let string = try Fixture("f(\"abc\n", syntax: .source); await string.write("g(1)")
        let comment = try Fixture("/* 説明\n", syntax: .source); await comment.write("kaku⏎")
        #expect(fence.text.hasSuffix("[1,2]") && string.text.hasSuffix("\ng(1)") && comment.text.hasSuffix("\nかく"))
    }
    @Test func whatCannotBeToldIsTypedAsAlways() async throws {
        let unreadable = try Fixture("```\n"); unreadable.client.tellsSurrounding = false; await unreadable.write("ab⏎")
        let cut = try Fixture(String(repeating: "あ", count: 1_200) + "\n```\n"); await cut.write("ab⏎")
        #expect(unreadable.text.hasSuffix("あb") && cut.text.hasSuffix("```\nあb") && cut.client.surroundingAsks == 1)
    }
    /// Adoption condition 3.
    @Test func kanaChosenHoldsUntilAnotherKindOfPlace() async throws {
        let h = try Fixture("```\nlet a = 1\n")
        await h.press(104); await h.write("nihongo⏎")
        // A shortcut that does not move the caret changes nothing.
        #expect(!(await h.press(1, .command, text: "s"))); await h.write("desu⏎")
        #expect(h.text.hasSuffix("let a = 1\nにほんごです"), "\(h.text)")
        // The closing fence is another kind of place: it is over, and the next fence is code again.
        await h.write("⏎```⏎kaku⏎⏎```⏎x")
        #expect(h.text.hasSuffix("にほんごです\n```\nかく\n```\nx"), "\(h.text)")
    }
    @Test func kanaChosenEndsWithTheFieldAndWithEnglish() async throws {
        let moved = try Fixture("```\n"); await moved.press(104); moved.session.deactivate(); moved.session.activate(moved.client); await moved.write("ab")
        let english = try Fixture("```\n"); await english.press(104); await english.press(102); await english.write("ab")
        // Back in hiragana from the menu: the choice of kana was taken back by 英数.
        english.session.selectInputMode(.hiragana); await english.write("cd")
        #expect(moved.text == "```\nab" && english.text == "```\nabcd", "\(moved.text) \(english.text)")
    }
    @Test func englishModeNeitherReadsNorSwitches() async throws {
        let h = try Fixture("本文 "); await h.press(102); await h.write("`ab` c")
        #expect(h.text == "本文 `ab` c" && h.client.surroundingAsks == 0 && h.session.inputBehaviorMode == .direct)
    }
    /// Adoption condition 4: where reading is not allowed, nothing is read and keys are typed as always.
    @Test func nothingIsReadWhereItIsNotAllowed() async throws {
        let off = try Fixture("```\n"); off.enabled = false
        let protected = try Fixture("```\n"); protected.client.secureInput = true
        let privately = try Fixture("```\n"); privately.privately = true
        let application = try Fixture("```\n", syntax: .off)
        let onlyApplication = try Fixture("```\n", syntax: .source); onlyApplication.enabled = false
        for h in [off, protected, privately, application, onlyApplication] {
            await h.write("ab")
            #expect(h.client.surroundingAsks == 0 && h.client.reads.isEmpty && h.session.markedText == "あb" && h.text == "```\nあb", "\(h.text)")
        }
    }
    @Test func onlyTheTextBeforeTheCaretIsReadAndLettersNeedNoReading() async throws {
        let before = String(repeating: "x", count: 1_500) + "\n```ts\n"
        let h = try Fixture(before); h.client.document.append("\nafter"); await h.write("const")
        #expect(h.client.surroundingAsks == 1 && h.client.reads.count == 1)
        #expect(h.client.reads.allSatisfy { NSMaxRange($0) == before.utf16.count && $0.length == CodePlaces.readLimitUTF16 })
        await h.write("(a)")
        #expect(h.client.surroundingAsks == 3 && h.text.hasSuffix("```ts\nconst(a)\nafter"), "\(h.client.surroundingAsks) \(h.text)")
        // A caret that moved is read again.
        h.client.selection.location -= 1; await h.write("b")
        #expect(h.client.surroundingAsks == 4)
    }
}
