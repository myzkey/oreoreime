import Foundation
import Testing
import Domain
import Application
@testable import Session

@Suite("計算式の結果") struct CalculationTests {
    @Test(arguments: [
        ("1280*1.1=", "1408"), ("(2+3)*4=", "20"), ("１２８０＊１．１＝", "1408"), ("（２＋３）×４＝", "20"),
        ("1280*1。1=", "1408"), ("10ー3=", "7"), ("3、000*2=", "6000"), ("1,234,567+1=", "1234568"),
        ("1+2*3-4/2=", "5"), ("0.1+0.2=", "0.3"), ("10/4=", "2.5"), ("10÷3=", "3.3333333333"), ("2/3=", "0.6666666667"),
        ("1/3*3=", "1"), ("3-5=", "-2"), ("-5+3=", "-2"), ("2*-3=", "-6"), ("((1+2)*(3+4))=", "21"), ("5-5=", "0"),
        ("999999999999999*100=", "99999999999999900"), ("100/3/3*9=", "100")
    ]) func valuesAreExact(expression: String, value: String) {
        #expect(Calculation.result(of: expression) == value)
    }
    @Test(arguments: [
        "", "=", "＝", "12=", "-5=", "(5)=", "12+3", "1+=", "+1=", "*2=", "1++2=", "1+-2=", "(1+2=", "1+2)=", "()=", "1/0=", "1/(2-2)=",
        "1..2+1=", "1.+1=", ".5+1=", "1,00+1=", "1,0000+1=", "1.5,000+1=", "1+2==", "=1+2=", "2^3=", "abs(1)=", "あ+1=", "1 + 2=",
        "0.00001*0.000001=", "1234567890123456+1=", "999999999999999*999999999999999="
    ]) func othersOfferNothing(expression: String) {
        #expect(Calculation.result(of: expression) == nil)
    }
    @Test func extremeInputEndsAtOnce() {
        let start = ContinuousClock.now
        for text in [String(repeating: "(", count: 100_000) + "=", String(repeating: "(", count: 31) + "1+1" + String(repeating: ")", count: 29) + "=",
                     String(repeating: "9*", count: 31) + "9=", String(repeating: "1/3*", count: 15) + "1="] {
            _ = Calculation.result(of: text)
        }
        #expect(start.duration(to: .now) < .seconds(1))
        #expect(Calculation.result(of: String(repeating: "(", count: 30) + "1+1" + String(repeating: ")", count: 30) + "=") == "2")
        var generator = SystemRandomNumberGenerator()
        for _ in 0..<20_000 {
            let text = String((0..<Int.random(in: 0..<24, using: &generator)).map { _ -> Character in "0123456789+-*/.,()".randomElement(using: &generator)! })
            if let value = Calculation.result(of: text + "=") { #expect(Decimal(string: value) != nil) }
        }
    }
    @Test func theExpressionStaysFirst() async throws {
        let engine = ScriptedEngine([try (0..<12).map { try testCandidate($0 == 0 ? "1+2=" : "式\($0)", reading: "1+2=", rank: $0, count: 4) }])
        let found = try await ConversionService(engine: engine, store: MemoryPolicyStore()).convert("1+2=").candidates.map(\.key.surface)
        #expect(Array(found.prefix(3)) == ["1+2=", "3", "式1"] && found.filter { $0 == "3" }.count == 1)
        let block = try CandidateRule(key: CandidateKey(reading: "1+2=", surface: "3"), kind: .block, weight: 0)
        let blocked = MemoryPolicyStore(); await blocked.setRule(block)
        #expect(try await !ConversionService(engine: engine, store: blocked).convert("1+2=").candidates.contains { $0.key.surface == "3" })
    }
    private func engine() throws -> ScriptedEngine { ScriptedEngine([[try testCandidate("12+3=", reading: "12+3=", count: 5)]]) }
    @MainActor @Test func resultsAreInsertedOnlyWhenChosenAndNeverLearned() async throws {
        let h = try SessionFixture(engine: self.engine()); await h.convert("12+3=")
        #expect(h.client.marked.last?.text == "12+3=" && h.presenter.candidates.map(\.key.surface) == ["12+3=", "15"])
        h.press(49); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["15"])
        #expect(await h.store.confirmations.isEmpty)
        await h.convert("12+3="); h.press(36); await h.session.waitForIdle()
        #expect(h.client.inserted == ["15", "12+3="])
    }
    @MainActor @Test func suggestionsIncludeTheResultWhileTyping() async throws {
        let h = try SessionFixture(engine: self.engine(), automaticSuggestionsEnabled: { true }, liveConversionEnabled: { true })
        h.type("12+3="); await h.session.waitForIdle()
        #expect(h.session.suggesting && h.presenter.candidates.map(\.key.surface) == ["12+3=", "15"])
        #expect(h.client.marked.last?.text == "12+3=")
        h.press(36); await h.session.waitForIdle(); #expect(h.client.inserted == ["12+3="])
    }
}
