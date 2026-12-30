import CoreGraphics
import Foundation
import Testing
import Domain
import Application
import Infrastructure
@testable import Session

/// The rules alone: nothing here converts.
@Suite("校正の規則") struct ProofreadingRuleTests {
    private func fixes(_ text: String) -> [String] { Proofreader.suggestions(in: text).map { $0.applied(to: text) } }

    @Test("Mistakes are found with a fix and a reason", arguments: [
        ("私のの本", "私の本"), ("本をを読む", "本を読む"), ("それがが問題", "それが問題"), ("今日はは晴れ", "今日は晴れ"), ("えー、、それで", "えー、それで"),
        ("本がを読む", "本を読む"), ("本がを読む", "本が読む"),
        ("映画を見れる", "映画を見られる"), ("明日来れない", "明日来られない"), ("朝早く起きれた", "朝早く起きられた"), ("全部食べれます", "全部食べられます"),
        ("頭痛が痛い", "頭が痛い"), ("馬から落馬した", "落馬した"), ("後で後悔する", "後悔する"), ("一番最初に", "最初に"), ("違和感を感じた", "違和感を覚えた"),
        ("被害を被った", "被害を受けた"), ("返事を返した", "返事をした"), ("製造メーカーの", "メーカーの"),
        ("始めまして", "初めまして"), ("以外と簡単", "意外と簡単"), ("的を得た意見", "的を射た意見"), ("汚名挽回", "汚名返上"), ("絶対絶命", "絶体絶命"),
        ("完壁です", "完璧です"), ("こんにちわ", "こんにちは"), ("読みずらい", "読みづらい"), ("そのとうり", "そのとおり"), ("一つづつ", "一つずつ"),
        ("ですです", "です")
    ])
    func found(_ text: String, _ fixed: String) {
        let found = Proofreader.suggestions(in: text)
        #expect(found.contains { $0.applied(to: text) == fixed }, "\(text) → \(fixes(text))")
        #expect(found.allSatisfy { !$0.reason.isEmpty && $0.original != $0.replacement && Array(text)[$0.range].elementsEqual($0.original) })
    }

    /// Right Japanese that a careless rule would flag.
    @Test("Right expressions are left alone", arguments: [
        "", "私の本を読む", "ののしる", "人をののしる", "それががんばる", "それががっかりだ", "すもももももももものうち", "ははは", "へへへ", "あのね、、、",
        "年をとる", "家をでる", "痛みをがまんする", "顔をにらむ", "東京には行く", "大阪での話", "駅へも寄る", "髪をととのえる", "がんばろう",
        "見れば分かる", "来れば会える", "出来れば早く", "食べれば治る", "見られる", "入れる", "これる", "見せる", "受け入れる",
        "頭が痛い", "頭痛がする", "歌を歌う", "最初に", "炎天下の下町", "家族一同に会う", "家族以外と話す", "彼以外とは", "意外と簡単",
        "初めまして", "仕事を始めました", "棟梁", "とうりょう", "さとうりんご", "こづつみ", "こんにちは", "必要", "完璧"
    ])
    func leftAlone(_ text: String) { #expect(Proofreader.suggestions(in: text).isEmpty, "\(text) → \(fixes(text))") }

    @Test func fixesAreAppliedWithoutOverlapping() {
        let text = "私のの頭痛が痛い"
        let found = Proofreader.suggestions(in: text)
        #expect(found.map(\.kind) == [.repeated, .redundant])
        #expect(Proofreader.applying(found, to: text) == "私の頭が痛い")
        // Two ways to fix the same place: only the first is taken.
        let pair = Proofreader.suggestions(in: "本がを読む")
        #expect(pair.count == 2 && Proofreader.applying(pair, to: "本がを読む") == "本が読む")
    }
    @Test func longTextIsNotLookedAt() {
        #expect(Proofreader.suggestions(in: String(repeating: "私のの本", count: 200)).isEmpty)
        #expect(Proofreader.suggestions(in: "😀私のの本😀").first?.range == 2..<4)
    }
    @Test func everyRuleHasAReasonAndChangesSomething() {
        for phrase in Proofreader.phrases { #expect(!phrase.reason.isEmpty && phrase.wrong != phrase.right && phrase.reason.count <= 24, "\(phrase.wrong)") }
        #expect(Set(Proofreader.phrases.map(\.wrong)).count == Proofreader.phrases.count)
    }
}

@MainActor @Suite("校正の操作") struct ProofreadingSessionTests {
    @MainActor private final class Fixture {
        let client = TestClient(), presenter = TestPresenter(), store = SessionStore(), session: InputSession
        init(enabled: Bool = true, surfaces: [String] = ["頭痛が痛い", "頭痛が居たい"]) throws {
            let reading = "ずつうがいたい"
            let list = try surfaces.enumerated().map { try testCandidate($1, reading: reading, rank: $0, count: reading.count) }
            session = InputSession(composer: RomanComposer(), engine: ScriptedEngine([list]), store: store, presenter: presenter,
                                   automaticSuggestionsEnabled: { false }, proofreads: { enabled })
            session.activate(client)
        }
        @discardableResult func press(_ code: UInt16, _ modifiers: KeyModifiers = [], text: String? = nil) -> Bool {
            session.handle(InputKey(code, text: text, modifiers: modifiers), client: client)
        }
        func type(_ text: String) { for character in text { press(0, text: String(character)) } }
        func convert() async { type("zutsuugaitai"); press(49); await session.waitForIdle() }
        func proofread() async { press(40, [.control, .option]); await session.waitForIdle() }
    }

    @Test func fixesAreOfferedWithReasonsAndNothingChangesByItself() async throws {
        let h = try Fixture(); await h.convert()
        let before = h.presenter.candidates.map(\.key.surface)
        #expect(before.first == "頭痛が痛い")
        await h.proofread()
        #expect(h.presenter.candidates.map(\.key.surface) == ["頭痛が痛い", "頭が痛い"])
        #expect(h.presenter.candidates.map(\.detail) == ["そのまま", "重ね言葉（頭痛＝頭が痛い）"])
        // The text as it was stays selected.
        #expect(h.session.selected == 0 && h.session.markedText == "頭痛が痛い" && h.client.inserted.isEmpty && h.presenter.message != nil)
        // Escape returns to the candidates from before.
        h.press(53)
        #expect(h.presenter.candidates.map(\.key.surface) == before && h.session.selecting && h.client.inserted.isEmpty)
    }
    @Test func aChosenFixIsConfirmedWithoutLearningAndCanBeTakenBack() async throws {
        let h = try Fixture(); await h.convert(); await h.proofread()
        h.press(49); #expect(h.session.markedText == "頭が痛い" && h.client.inserted.isEmpty)
        h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["頭が痛い"])
        #expect(await h.store.confirmations.isEmpty)
        // Confirming the text as it is does not learn either.
        await h.convert(); await h.proofread(); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["頭が痛い", "頭痛が痛い"])
        #expect(await h.store.confirmations.isEmpty)
    }
    @Test func turnedOffOrNothingFoundLeavesTheCandidates() async throws {
        let off = try Fixture(enabled: false); await off.convert()
        let before = off.presenter.candidates
        await off.proofread()
        #expect(off.presenter.candidates == before && off.presenter.message == "校正は設定でオンにできます")
        let clean = try Fixture(surfaces: ["頭が痛い"]); await clean.convert(); await clean.proofread()
        #expect(clean.presenter.candidates.first?.key.surface == "頭が痛い" && clean.presenter.message == "校正の候補はありません")
        #expect(!clean.presenter.candidates.contains { $0.detail == "そのまま" })
        // A rule cannot be given to a fix.
        let h = try Fixture(); await h.convert(); await h.proofread(); h.press(49)
        h.press(35, [.control, .option]); await h.session.waitForIdle()
        #expect(await h.store.rules().isEmpty && h.presenter.message == "校正の候補にはルールを付けません")
    }
    @Test func nothingIsLookedAtInAProtectedField() async throws {
        let h = try Fixture(); await h.convert(); h.client.secureInput = true; await h.proofread()
        #expect(!h.presenter.candidates.contains { $0.detail == "そのまま" })
    }
    @Test func theKeyIsAnActionOfItsOwn() {
        #expect(InputAction.standard(for: CandidateShortcut(code: 40, modifiers: [.control, .option])) == .proofread)
        #expect(InputAction.proofread.scope == .selecting)
    }
}
