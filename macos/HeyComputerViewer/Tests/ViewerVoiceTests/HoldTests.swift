import Foundation
import Testing
@testable import ViewerVoice

@MainActor
struct HoldStateTests {
    @Test func aHoldFromBeginningToEnd() {
        let state = HoldState()
        let take = { state.take(HoldEvent(id: 1, what: $0)) }
        #expect(state.phase == .idle && !state.isHeld)
        take(.down)
        #expect(state.phase == .down && state.isHeld)
        take(.open)
        take(.level(0.4))
        take(.words(final: "Do I need ", live: "an umb"))
        #expect(state.phase == .open && state.isHeld)
        #expect(state.level == 0.4 && state.words == "Do I need an umb")
        take(.up(.speech, heldMs: 900, voiceMs: nil))
        #expect(state.phase == .speech && !state.isHeld && state.level == 0)
        #expect(state.words == "Do I need an umb")
        take(.text("Do I need an umbrella?"))
        #expect(state.phase == .text("Do I need an umbrella?"))
    }

    @Test func whatComesLateFromTheHoldBeforeIsNotShown() {
        let state = HoldState()
        state.take(HoldEvent(id: 1, what: .words(final: "One", live: "")))
        state.take(HoldEvent(id: 2, what: .down))
        #expect(state.words.isEmpty)
        state.take(HoldEvent(id: 1, what: .text("One.")))
        #expect(state.phase == .down && state.id == 2)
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

struct DestinationTests {
    private typealias Place = Destination.Place

    @Test func aQuestionOnTheScreenComesFirst() {
        let asks = Place(question: 7, turn: 9)
        #expect(Destination(prompt: nil, window: asks) == .answer(conversation: 7, inWindow: true))
        #expect(Destination(prompt: asks, window: nil) == .answer(conversation: 7, inWindow: false))
        let other = Place(question: 3, turn: 4)
        #expect(Destination(prompt: asks, window: other) == .answer(conversation: 7, inWindow: false))
        #expect(
            Destination(prompt: asks, window: Place(question: 3, turn: 4, hasFocus: true))
                == .answer(conversation: 3, inWindow: true)
        )
    }

    @Test func aConversationOnlyIfItsWindowHasTheFocus() {
        #expect(Destination(prompt: nil, window: Place(turn: 9, hasFocus: true)) == .conversation(turn: 9))
        #expect(Destination(prompt: nil, window: Place(turn: 9)) == .new)
        #expect(Destination(prompt: nil, window: Place(hasFocus: true)) == .new)
        #expect(Destination(prompt: Place(turn: 9, hasFocus: true), window: nil) == .new)
        #expect(Destination(prompt: nil, window: nil) == .new)
    }
}
