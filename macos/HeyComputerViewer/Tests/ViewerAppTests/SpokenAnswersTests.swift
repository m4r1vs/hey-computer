import Foundation
@testable import HeyComputerViewer
@testable import ViewerShared
@testable import ViewerVoice
import XCTest

/// Notes what it is to say. Nothing is played.
@MainActor
final class SilentVoice: Voice {
    private(set) var said: [String] = []
    private(set) var stops = 0
    private var ends: [@MainActor () -> Void] = []

    func say(_ sentence: String, in language: SpokenLanguage, done: @escaping @MainActor () -> Void) {
        said.append(sentence)
        ends.append(done)
    }

    func stop() {
        stops += 1
        endAll()
    }

    func endAll() {
        let all = ends
        ends = []
        for end in all { end() }
    }
}

/// Who speaks an answer: for each way in which one can come, every sentence once or not at all.
@MainActor
final class SpokenAnswersTests: XCTestCase {
    private var voice: SilentVoice!
    private var reader: Reader!
    private var answers: SpokenAnswers!
    private var turnsWithCards: Set<UInt64> = []

    override func setUp() async throws {
        voice = SilentVoice()
        reader = Reader(voice: voice)
        // The real rule is that of the bridge, with tests of its own. This one has the same shape: a
        // sentence that is being written is held back.
        answers = SpokenAnswers(reader: reader) { text, _, isOver, hasCards in
            await Task.yield()
            var parts = text.split(separator: "|", omittingEmptySubsequences: false).map(String.init)
            if !isOver { parts.removeLast() }
            if hasCards { parts = Array(parts.prefix(2)) }
            return .init(language: .en, sentences: parts.filter { !$0.isEmpty })
        } hasCards: { [unowned self] in turnsWithCards.contains($0) }
    }

    private func event(
        _ type: String, turn: UInt64? = 7, stream: UInt64 = 1, from page: String = "prompt", spoken: Bool = true,
        _ more: [String: AnyCodable] = [:]
    ) {
        var data = more
        data["turnId"] = turn.map { .uint($0) }
        if spoken { data["spoken"] = .bool(true) }
        answers.take(BridgeEvent(event: type, streamId: "\(stream)", data: .object(data)), from: page)
    }

    private func chunk(_ text: String, turn: UInt64 = 7, stream: UInt64 = 1, from page: String = "prompt", spoken: Bool = true) {
        event("stream_chunk", turn: turn, stream: stream, from: page, spoken: spoken, ["delta": .string(text)])
    }

    private func notify(_ text: String, turn: UInt64 = 7, kind: String = "completion") {
        answers.take(PresentNotificationRequest(title: "", body: text, kind: kind, turnId: turn))
    }

    private func said(_ expected: [String], line: UInt = #line) async {
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(voice.said, expected, line: line)
    }

    func testAnAnswerIsReadWhileItIsWritten() async {
        event("stream_start")
        chunk("One.|Tw")
        await said(["One."])
        chunk("o.|Thr")
        await said(["One.", "Two."])
        chunk("ee.")
        event("stream_done", ["markdown": "One.|Two.|Three."])
        await said(["One.", "Two.", "Three."])
        XCTAssertEqual(reader.reading, "turn-7")
        voice.endAll()
        XCTAssertNil(reader.reading)
    }

    func testWhatWasTypedIsNotRead() async {
        event("stream_start", spoken: false)
        chunk("One.|Two.", spoken: false)
        event("stream_done", spoken: false, ["markdown": "One.|Two."])
        notify("One.|Two.")
        await said([])
    }

    /// The prompt asked, and its conversation is then opened in the window.
    func testTwoPagesWithTheSameTurnReadItOnce() async {
        event("stream_start")
        chunk("One.|Two.|Thr")
        event("stream_snapshot", stream: 4, from: "window", spoken: false, ["markdown": "One.|Two.|Thr"])
        chunk("ee.|", stream: 4, from: "window", spoken: false)
        chunk("ee.|")
        event("stream_done", stream: 4, from: "window", spoken: false, ["markdown": "One.|Two.|Three."])
        event("stream_done", ["markdown": "One.|Two.|Three."])
        await said(["One.", "Two.", "Three."])
    }

    func testAPromptThatIsClosedLeavesTheRestToTheNotification() async {
        event("stream_start")
        chunk("One.|Tw")
        await said(["One."])
        notify("One.|Two.")
        await said(["One.", "Two."])
        // It can come again, as an update.
        notify("One.|Two.")
        await said(["One.", "Two."])
    }

    /// The card came after the prompt was closed, so no stream has told of it.
    func testTheRestOfAnAnswerWithACardIsOnTheCard() async {
        turnsWithCards = [7]
        event("stream_start")
        notify("One.|Two.|Three.")
        await said(["One.", "Two."])
    }

    func testAnAnswerThatWasReadIsNotReadAgainFromItsNotification() async {
        event("stream_start")
        event("stream_done", ["markdown": "One."])
        notify("One.")
        await said(["One."])
    }

    /// The daemon sends this Mac also what was asked for on the phone, and there the phone speaks.
    func testWhatWasAskedElsewhereIsNotRead() async {
        notify("One.|Two.", turn: 9)
        event("stream_snapshot", turn: 9, spoken: false, ["markdown": "One.|Two.|"])
        event("stream_done", turn: 9, spoken: false, ["markdown": "One.|Two."])
        await said([])
    }

    func testAQuestionIsNotReadFromANotification() async {
        event("stream_start")
        notify("Which day?", kind: "question")
        await said([])
    }

    /// Spoken into a conversation where Computer is still writing. Only what it says after that is an answer.
    func testAMessageThatARunningTurnTakesIsAnsweredFromThereOn() async {
        event("stream_snapshot", turn: 5, stream: 1, from: "window", spoken: false, ["markdown": "Old.|Older.|"])
        chunk("Oldest.|", turn: 5, stream: 1, from: "window", spoken: false)
        event("stream_start", turn: 8, stream: 2, from: "window")
        event("stream_taken", turn: 8, stream: 2, from: "window", ["takenBy": 5])
        chunk("New.|", turn: 5, stream: 1, from: "window", spoken: false)
        event("stream_done", turn: 5, stream: 1, from: "window", spoken: false, ["markdown": "Old.|Older.|Oldest.|New."])
        await said(["New."])
    }

    /// The same, and the page comes to the turn only afterwards.
    func testAPageThatAttachesLaterDoesNotReadWhatWasThere() async {
        event("stream_start", turn: 8)
        event("stream_taken", turn: 8, ["takenBy": 5])
        event("stream_snapshot", turn: 5, stream: 2, spoken: false, ["markdown": "Old.|Old"])
        chunk("er.|New.|", turn: 5, stream: 2, spoken: false)
        await said(["er.", "New."])
    }

    func testWhatIsSaidBeforeAQuestionAndAfterItsAnswer() async {
        event("stream_start")
        chunk("There are two.")
        event("stream_question")
        await said(["There are two."])
        voice.endAll()
        XCTAssertNil(reader.reading)
        chunk("|Done.|And")
        event("stream_done", ["markdown": "There are two.|Done.|And more."])
        await said(["There are two.", "Done.", "And more."])
    }

    /// The daemon stores an answer without the space around it.
    func testAStoredAnswerThatBeginsInAnotherWayIsReadToItsEnd() async {
        event("stream_start")
        chunk(" There are two.")
        event("stream_question")
        await said([" There are two."])
        chunk("|Done.")
        event("stream_done", ["markdown": "There are two.|Done."])
        await said([" There are two.", "Done."])
        voice.endAll()
        XCTAssertNil(reader.reading)
    }

    /// Nothing of it is said then, because nobody knows what is new.
    func testAnEndThatDoesNotFitEndsTheReading() async {
        event("stream_start")
        chunk("One.|Tw")
        await said(["One."])
        answers.adopt(turn: 7)
        notify("Something else.")
        await said(["One."])
        voice.endAll()
        XCTAssertNil(reader.reading)
    }

    func testATurnThatIsAnsweredByVoiceIsReadFromThereOn() async {
        event("stream_start", spoken: false)
        chunk("There are two.", spoken: false)
        event("stream_question", spoken: false)
        answers.adopt(turn: 7)
        chunk("|Done.|", spoken: false)
        event("stream_done", spoken: false, ["markdown": "There are two.|Done."])
        await said(["Done."])
    }

    /// The daemon takes back what it sent and sends it again, after a wait.
    func testTheSameTextAgainIsNotReadAgain() async {
        event("stream_start")
        chunk("One.|Two.|")
        await said(["One.", "Two."])
        event("stream_reset")
        chunk("One.|")
        chunk("Two.|")
        chunk("Three.|")
        event("stream_done", ["markdown": "One.|Two.|Three."])
        await said(["One.", "Two.", "Three."])
        XCTAssertEqual(voice.stops, 0)
    }

    func testAnotherTextTakesThePlaceOfTheFirst() async {
        event("stream_start")
        chunk("One.|Two.|")
        await said(["One.", "Two."])
        event("stream_reset")
        chunk("Uno.|")
        await said(["One.", "Two.", "Uno."])
        XCTAssertEqual(voice.stops, 1)
    }

    func testSilenceIsForGood() async {
        event("stream_start")
        chunk("One.|Two")
        await said(["One."])
        answers.silence()
        XCTAssertNil(reader.reading)
        chunk(".|Three.|")
        event("stream_done", ["markdown": "One.|Two.|Three."])
        notify("One.|Two.|Three.")
        await said(["One."])
        // But not for the next one.
        event("stream_start", turn: 8, stream: 2)
        event("stream_done", turn: 8, stream: 2, ["markdown": "Next."])
        await said(["One.", "Next."])
    }

    func testAnAnswerThatFailsIsOver() async {
        event("stream_start")
        chunk("One.|Tw")
        await said(["One."])
        event("stream_error", ["message": "no"])
        notify("One.|Two.")
        await said(["One."])
        voice.endAll()
        XCTAssertNil(reader.reading)
    }

    func testTheButtonReadsAnyAnswerAndStopsIt() async {
        var isRead = await answers.toggle(turn: 3, text: "One.|Two.")
        XCTAssertTrue(isRead)
        XCTAssertEqual(reader.reading, SpokenAnswers.name(ofTurn: 3))
        XCTAssertEqual(voice.said, ["One.", "Two."])
        isRead = await answers.toggle(turn: 3, text: "One.|Two.")
        XCTAssertTrue(isRead)
        XCTAssertNil(reader.reading)
        _ = await answers.toggle(turn: 3, text: "One.")
        _ = await answers.toggle(turn: 4, text: "Four.")
        XCTAssertEqual(reader.reading, SpokenAnswers.name(ofTurn: 4))
        isRead = await answers.toggle(turn: 5, text: "")
        XCTAssertFalse(isRead)
    }
}
