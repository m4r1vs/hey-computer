import Foundation
import Testing
@testable import ViewerVoice

/// The same cases as for the overlay on Linux (`src/viewer_core/voice.rs`).
@MainActor
struct VoiceFixtureTests {
    private struct Fixture: Decodable {
        struct Step: Decodable {
            let event: [String: Value], phase: Value, words: String, level: Double?
        }

        struct Case: Decodable {
            struct Place: Decodable { let question: UInt64?, turn: UInt64?, hasFocus: Bool? }
            let why: String, overlay: Place?, window: Place?, goes: Value
        }

        let feed: [Step], destinations: [Case]
    }

    private enum Value: Decodable, Equatable {
        case text(String), number(Double), flag(Bool), fields([String: Value])

        init(from decoder: any Decoder) throws {
            let value = try decoder.singleValueContainer()
            if let flag = try? value.decode(Bool.self) {
                self = .flag(flag)
            } else if let number = try? value.decode(Double.self) {
                self = .number(number)
            } else if let text = try? value.decode(String.self) {
                self = .text(text)
            } else {
                self = .fields(try value.decode([String: Value].self))
            }
        }

        var string: String { if case .text(let text) = self { text } else { "" } }
        var double: Double { if case .number(let number) = self { number } else { 0 } }
    }

    private func fixture() throws -> Fixture {
        let file = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../tests/fixtures/voice.json")
        return try JSONDecoder().decode(Fixture.self, from: Data(contentsOf: file.standardizedFileURL))
    }

    /// Nil for what this app has no word for.
    private func what(_ event: [String: Value]) -> HoldEvent.What? {
        func string(_ name: String) -> String { event[name]?.string ?? "" }
        switch string("event") {
        case "down": return .down
        case "open": return .open
        case "level": return .level(event["level"]?.double ?? 0)
        case "words": return .words(final: string("final"), live: string("live"))
        case "up": return HoldVerdict(rawValue: string("verdict")).map { .up($0, heldMs: 0, voiceMs: nil) }
        case "text": return .text(string("text"))
        case "cancelled": return .cancelled
        case "failed": return HoldFailure(rawValue: string("reason")).map { .failed($0) }
        default: return nil
        }
    }

    @Test func aHoldIsWhatTheFeedSays() throws {
        let state = HoldState()
        for step in try fixture().feed {
            if let what = what(step.event) { state.take(HoldEvent(id: Int(step.event["id"]?.double ?? 0), what: what)) }
            let phase: Value = switch state.phase {
            case .text(let text): .fields(["text": .text(text)])
            case .failed(let reason): .fields(["failed": .text(reason.rawValue)])
            default: .text("\(state.phase)")
            }
            #expect(phase == step.phase && state.words == step.words && state.level == step.level ?? 0, "after \(step.event)")
        }
    }

    @Test func theWordsGoToWhatIsOnTheScreen() throws {
        func place(_ place: Fixture.Case.Place?) -> Destination.Place? {
            place.map { .init(question: $0.question, turn: $0.turn, hasFocus: $0.hasFocus ?? false) }
        }
        for one in try fixture().destinations {
            let goes: Value = switch Destination(prompt: place(one.overlay), window: place(one.window)) {
            case .answer(let conversation, let inWindow):
                .fields(["answer": .number(Double(conversation)), "inWindow": .flag(inWindow)])
            case .conversation(let turn): .fields(["turn": .number(Double(turn))])
            case .new: .text("new")
            }
            #expect(goes == one.goes, "\(one.why)")
        }
    }
}

struct LanguageChoiceTests {
    private func winner(_ last: SpokenLanguage, de: (String, Double)?, en: (String, Double)?) -> SpokenLanguage? {
        var choice = LanguageChoice(last: last)
        if let de { choice.take(de.0, isFinal: true, confidence: de.1, from: .de) }
        if let en { choice.take(en.0, isFinal: true, confidence: en.1, from: .en) }
        return choice.winner?.language
    }

    @Test func theSurerOneWinsAndACloseCallGoesToTheLastLanguage() {
        #expect(winner(.de, de: ("Wie geht", 0.4), en: ("How are you", 0.9)) == .en)
        #expect(winner(.de, de: ("Hallo", 0.85), en: ("Hello", 0.9)) == .de)
        #expect(winner(.en, de: ("Hallo", 0.9), en: ("Hello", 0.85)) == .en)
        #expect(winner(.de, de: nil, en: ("Hello", 0.1)) == .en)
        #expect(winner(.de, de: ("  ", 1), en: ("Hello", 0.1)) == .en)
        #expect(winner(.de, de: nil, en: nil) == nil)
    }

    @Test func aResultReplacesTheOneBeforeUntilItIsFinal() {
        var heard = LanguageChoice.Heard()
        heard.take("Do", isFinal: false, confidence: nil)
        heard.take("Do I need", isFinal: false, confidence: nil)
        #expect(heard.text == "Do I need" && heard.confidence == nil)
        heard.take("Do I need it. ", isFinal: true, confidence: 1)
        heard.take("No", isFinal: false, confidence: 0)
        #expect(heard.final == "Do I need it. " && heard.live == "No")
        #expect(heard.text == "Do I need it. No")
        #expect(abs((heard.confidence ?? 0) - 14.0 / 16) < 0.001)
    }

    @Test func whileSomebodySpeaksTheLastLanguageIsShown() {
        var choice = LanguageChoice(last: .de)
        choice.take("Hello", isFinal: false, confidence: nil, from: .en)
        #expect(choice.now?.text == "Hello")
        choice.take("Hallo", isFinal: false, confidence: nil, from: .de)
        #expect(choice.now?.text == "Hallo")
    }
}

struct LoudnessTests {
    @Test func itIsBetweenNothingAndOne() {
        #expect(Loudness.level(of: []) == 0)
        #expect(Loudness.level(of: [0, 0, 0]) == 0)
        #expect(Loudness.level(of: [.max, .min]) == 1)
        let voice = Loudness.level(of: [1000, -1000])
        #expect(voice > 0.4 && voice < 0.7)
    }

    @Test func itIsToldAtMostThirtyTimesASecond() {
        var loudness = Loudness()
        let start = ContinuousClock.now
        let told = (0..<200).compactMap { loudness.take([3000, -3000], at: start + .milliseconds($0 * 5)) }
        #expect(told.count <= 30 && told.count >= 24)
        // A loud sound between two of them is not lost, and silence comes slowly.
        #expect(loudness.take([.max, .min], at: start + .milliseconds(996)) == nil)
        #expect(loudness.take([0], at: start + .milliseconds(1100)) == 1)
        #expect(loudness.take([0], at: start + .milliseconds(1200)) == 0.8)
    }
}
