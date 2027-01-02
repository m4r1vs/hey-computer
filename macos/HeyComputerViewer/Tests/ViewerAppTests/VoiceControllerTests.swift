import AppKit
import Foundation
@testable import HeyComputerViewer
import os
import SwiftUI
@testable import ViewerConversation
import ViewerLook
@testable import ViewerShared
@testable import ViewerVoice
import XCTest

/// Opens at once and gives one loud moment.
final class ReadySource: SoundSource {
    private let on = OSAllocatedUnfairLock(initialState: false)
    var isOn: Bool { on.withLock { $0 } }

    func start(_ take: @escaping @Sendable (SoundEvent) -> Void) {
        on.withLock { $0 = true }
        take(.samples([9000, -9000]))
    }
    func stop(_ done: @escaping @Sendable () -> Void) {
        on.withLock { $0 = false }
        done()
    }
}

/// Hears what it is told to, a part of it while the key is still down.
final class ToldEar: Ear {
    /// The one for the next hold is made before anybody knows what that says.
    private let words: OSAllocatedUnfairLock<String>
    private var text: String { words.withLock { $0 } }
    private let isDeaf: OSAllocatedUnfairLock<Bool>
    init(_ words: OSAllocatedUnfairLock<String>, isDeaf: OSAllocatedUnfairLock<Bool> = .init(initialState: false)) {
        (self.words, self.isDeaf) = (words, isDeaf)
    }

    func prepare() async throws {}
    func listen(_ words: @escaping @Sendable (LiveWords) -> Void) async throws {
        if !text.isEmpty { words(LiveWords(final: "", live: text.split(separator: " ").prefix(2).joined(separator: " "))) }
    }
    func hear(_ samples: [Int16]) {}
    func finish() async throws -> String {
        if isDeaf.withLock({ $0 }) { throw CocoaError(.featureUnsupported) }
        return text
    }
    func cancel() async {}
}

/// From the key to the spoken answer, with the real bridge and a daemon of the test's own. The key, the
/// microphone, the recogniser and the voice are made up. Nothing is shown or played.
@MainActor
final class VoiceControllerTests: XCTestCase {
    private var daemon: ScratchDaemon!
    private var window: AppState!
    private var prompt: AppState!
    private var voice: SilentVoice!
    private var controller: VoiceController!
    private var settings: UserDefaults!
    private let microphone = ReadySource()
    private let suite = "hc-voice-\(UUID().uuidString)"

    /// What the next hold hears.
    private let heard = OSAllocatedUnfairLock(initialState: "")
    private var words: String {
        get { heard.withLock { $0 } }
        set { heard.withLock { $0 = newValue } }
    }
    /// The recogniser fails.
    private var isDeaf: Bool {
        get { deaf.withLock { $0 } }
        set { deaf.withLock { $0 = newValue } }
    }
    private let deaf = OSAllocatedUnfairLock(initialState: false)
    private var places: (prompt: Destination.Place?, window: Destination.Place?) = (nil, nil)
    private var moments: [VoiceController.Moment] = []
    private var explained: [VoicePermissions.Kind] = []
    private var notNow: () -> Void = {}

    override func setUp() async throws {
        daemon = try ScratchDaemon(script: [
            "turns": [
                ["match": "tell me of the ferry", "steps": [
                    ["chunk": "It leaves at **nine**. It is slow, "], ["sleep_ms": 300], ["chunk": "e.g. in winter. Take a book."],
                ]],
                // The daemon keeps a short beginning back, which could be a remark on the next step.
                ["match": "look it up", "steps": [
                    ["chunk": "I look it up. \(String(repeating: "It is a long list, ", count: 13))"], ["sleep_ms": 1_500], ["chunk": "and there it is."],
                ]],
                ["match": "what weather", "steps": [
                    ["sleep_ms": 300], OverlayTests.card("weather", "expand/weather_rain_week"), ["chunk": "It rains. It is cold. It is windy."],
                ]],
                ["match": "only code", "steps": [["chunk": "```sh\nls\n```"]]],
                ["match": "and back", "steps": [["chunk": "Back at five."]]],
            ],
            "default": ["echo"],
        ])
        try await daemon.start()
        settings = try XCTUnwrap(UserDefaults(suiteName: suite))
        window = makeState(isPrompt: false)
        prompt = makeState(isPrompt: true)
        voice = SilentVoice()
        controller = VoiceController(
            window: window, prompt: prompt,
            surroundings: .init(
                places: { [unowned self] in places },
                show: { [unowned self] moment in
                    moments.append(moment)
                    switch moment {
                    case .spoken: places.prompt = .init()
                    case .tapped: places.prompt = places.prompt == nil ? .init() : nil
                    default: break
                    }
                },
                settle: {},
                hasKeyboard: { true },
                explain: { [unowned self] in (explained, notNow) = (explained + [$0], $1) }
            ),
            settings: settings, source: microphone, makeEar: { [heard, deaf] in ToldEar(heard, isDeaf: deaf) }, voice: voice,
            tap: HoldKeyTap(isAllowed: { false })
        )
        await window.boot()
        await prompt.boot()
    }

    override func tearDown() async throws {
        controller?.stop()
        await window?.bridge.stop()
        await prompt?.bridge.stop()
        settings?.removePersistentDomain(forName: suite)
        if let daemon {
            await daemon.stop()
            daemon.remove()
        }
    }

    private func makeState(isPrompt: Bool) -> AppState {
        AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ), isPrompt: isPrompt)
    }

    private func until(_ what: String, line: UInt = #line, _ isTrue: () -> Bool) async throws {
        let end = Date(timeIntervalSinceNow: 20)
        while Date.now < end {
            if isTrue() { return }
            try? await Task.sleep(for: .milliseconds(5))
        }
        XCTFail(
            "not in 20 s: \(what), said \(voice.said), \(controller.hold.phase), \(toasts(window)), \(toasts(prompt))", line: line
        )
        throw CancellationError()
    }

    private func toasts(_ page: AppState) -> [String] { page.toasts.map(\.message) }

    private func turns(_ state: AppState) -> [ViewerTurn] {
        state.conversation.state.items.compactMap { if case .turn(let turn) = $0 { turn.turn } else { nil } }
    }

    private func hold(_ text: String, isSpace: Bool = false, line: UInt = #line) async throws {
        words = text
        let now = ContinuousClock.now
        controller.pressed(at: now, isSpace: isSpace)
        XCTAssertTrue(controller.hold.isHeld, line: line)
        try await until("the words are there", line: line) { text.isEmpty || !controller.hold.live.isEmpty }
        controller.released(at: now + .milliseconds(700))
    }

    private func untilAnswered(_ state: AppState, _ count: Int, line: UInt = #line) async throws {
        try await until("\(count) answers", line: line) {
            turns(state).count == count && turns(state).allSatisfy { $0.status == "completed" } && !state.isStreaming
        }
    }

    func testARequestIsSpokenFromTheKeyToTheAnswer() async throws {
        try await hold("tell me of the ferry")
        try await untilAnswered(prompt, 1)
        XCTAssertEqual(moments, [.held, .spoken, .sent])
        XCTAssertEqual(turns(prompt)[0].prompt, "tell me of the ferry")
        XCTAssertEqual(controller.hold.phase, .text("tell me of the ferry"))
        try await until("all of it is read") { voice.said.count == 3 }
        XCTAssertEqual(voice.said, ["It leaves at nine.", "It is slow, for example in winter.", "Take a book."])
        XCTAssertEqual(controller.reader.reading, "turn-1")
        voice.endAll()
        XCTAssertNil(controller.reader.reading)

        // Another one with the prompt still open is another conversation.
        try await hold("only code")
        try await until("the second") { turns(prompt).first?.prompt == "only code" && !prompt.isStreaming }
        XCTAssertEqual(turns(prompt).count, 1)
        // There is nothing in it to say, and the button says so where it is.
        XCTAssertEqual(voice.said.count, 3)
        controller.readAloud(turn: 2, text: turns(prompt)[0].markdown, on: prompt)
        try await until("it says so") { toasts(prompt) == [prompt.copy.action.nothingToRead] }
        XCTAssertEqual(toasts(window), [])
    }

    func testAnOpenConversationIsGoneOnWith() async throws {
        window.composerText = "tell me of the ferry"
        await window.sendPrompt()
        try await untilAnswered(window, 1)
        // It was typed.
        XCTAssertEqual(voice.said, [])
        places.window = .init(turn: window.lastTurnId, hasFocus: true)
        try await hold("and back")
        try await untilAnswered(window, 2)
        XCTAssertEqual(turns(window)[1].prompt, "and back")
        XCTAssertEqual(moments, [.held, .handedOver], "the answer is in the window, and not twice")
        try await until("it is read") { voice.said == ["Back at five."] }
        // By hand, and a second time to stop it.
        voice.endAll()
        controller.readAloud(turn: 1, text: turns(window)[0].markdown, on: window)
        try await until("it is read") { voice.said.count == 4 }
        XCTAssertEqual(controller.reader.reading, "turn-1")
        XCTAssertTrue(controller.escape())
        XCTAssertNil(controller.reader.reading)
        XCTAssertFalse(controller.escape())
    }

    func testATapOpensTheFieldAndEscapeThrowsTheWordsAway() async throws {
        words = "and back"
        let now = ContinuousClock.now
        controller.pressed(at: now)
        controller.released(at: now + .milliseconds(120))
        XCTAssertEqual(moments, [.held, .tapped])
        places.prompt = nil

        controller.pressed(at: now)
        try await until("words") { !controller.hold.live.isEmpty }
        controller.cancelled()
        XCTAssertEqual(controller.hold.phase, .cancelled)
        controller.released()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(moments, [.held, .tapped, .held, .thrownAway])
        XCTAssertTrue(turns(prompt).isEmpty && turns(window).isEmpty)
    }

    /// The key that works everywhere begins another conversation, and Space in the prompt goes on with that one.
    func testSpaceGoesOnWithTheConversationInThePrompt() async throws {
        try await hold("only code")
        try await untilAnswered(prompt, 1)
        places.prompt = .init(turn: prompt.lastTurnId, hasFocus: true)
        places.window = .init(turn: 7)
        try await hold("and back", isSpace: true)
        try await untilAnswered(prompt, 2)
        XCTAssertEqual(turns(prompt).map(\.prompt), ["only code", "and back"])
        // A short one is no more than that.
        moments = []
        let now = ContinuousClock.now
        controller.pressed(at: now, isSpace: true)
        controller.released(at: now + .milliseconds(120))
        XCTAssertEqual(moments, [.held, .thrownAway])
    }

    func testSilenceChangesNothingInAnOpenField() async throws {
        places.prompt = .init(hasFocus: true)
        try await hold("")
        try await until("it is over") { moments == [.held, .thrownAway] }
    }

    func testANewHoldStopsTheReading() async throws {
        try await hold("tell me of the ferry")
        try await until("it is read") { controller.reader.reading != nil }
        controller.pressed()
        XCTAssertNil(controller.reader.reading)
        let said = voice.said
        try await untilAnswered(prompt, 1)
        controller.cancelled()
        XCTAssertEqual(voice.said, said)
    }

    func testEscapeStopsTheReadingBetweenTwoSentences() async throws {
        try await hold("look it up")
        try await until("the first sentence") { voice.said == ["I look it up."] }
        voice.endAll()
        XCTAssertTrue(controller.escape())
        try await untilAnswered(prompt, 1)
        XCTAssertEqual(voice.said.count, 1)
        XCTAssertFalse(controller.escape())
    }

    /// With the prompt closed there is only the notification, and the bridge knows of the card.
    func testTheRestOfAnAnswerWithACardIsNotRead() async throws {
        try await hold("what weather")
        try await until("it is asked") { prompt.runningTurn != nil }
        let turn = try XCTUnwrap(prompt.runningTurn)
        prompt.leaveThread()
        var answer = ""
        for _ in 0..<400 where answer.isEmpty {
            let thread = try? await window.bridge.send(
                command: "load_thread", fields: ["turn_id": .uint(turn)], as: ViewerThread.self
            )
            if let found = thread?.turns.first, found.status == "completed" { answer = found.markdown }
            try await Task.sleep(for: .milliseconds(50))
        }
        controller.answers.take(PresentNotificationRequest(title: "", body: answer, kind: "completion", turnId: turn))
        try await until("its beginning is read") { !voice.said.isEmpty }
        XCTAssertEqual(voice.said, ["It rains.", "It is cold."])
    }

    func testAHoldThatFailsSaysSoWhereItsWordsWouldHaveGone() async throws {
        isDeaf = true
        controller.pressed()
        controller.released(at: .now + .milliseconds(700))
        try await until("the drop says so") { moments == [.held, .failed(prompt.copy.voice.failed)] }
        places.window = .init(turn: 1, hasFocus: true)
        controller.pressed()
        controller.released(at: .now + .milliseconds(700))
        // Nobody knows yet that there are words for the window.
        try await until("the drop says so") { moments.count == 4 && moments.last == .failed(prompt.copy.voice.failed) }
        XCTAssertEqual(toasts(window), [])
    }

    func testDictationGoesIntoTheField() async throws {
        window.composerText = "Please"
        words = "tell me of the ferry"
        controller.toggleDictation(into: window)
        XCTAssertTrue(controller.isDictating(into: window) && !controller.isDictating(into: prompt))
        try await until("live words") { window.composerText == "Please tell me" }
        // It is no hold of the key.
        XCTAssertEqual(controller.hold.phase, .idle)
        controller.toggleDictation(into: window)
        try await until("all words") { window.composerText == "Please tell me of the ferry" }
        XCTAssertFalse(controller.isDictating(into: window))

        // Escape takes them back.
        window.composerText = ""
        controller.toggleDictation(into: window)
        try await until("live words") { window.composerText == "tell me" }
        XCTAssertTrue(controller.escape())
        XCTAssertEqual(window.composerText, "")
        XCTAssertFalse(controller.isDictating(into: window))
    }

    /// In the field itself, before a word was heard.
    func testTypingEndsADictation() async throws {
        let host = NSHostingView(rootView: FloatingComposerView(appState: window, stage: ComposerStage()) { _ in })
        let page = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 200), styleMask: [.borderless], backing: .buffered, defer: false)
        page.isReleasedWhenClosed = false
        page.contentView = host
        host.layoutSubtreeIfNeeded()
        func find(_ view: NSView) -> NSTextView? { view as? NSTextView ?? view.subviews.lazy.compactMap(find).first }
        let field = try XCTUnwrap(find(host))

        controller.toggleDictation(into: window)
        XCTAssertTrue(microphone.isOn)
        field.insertText("No", replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertFalse(microphone.isOn || controller.isDictating(into: window))
        XCTAssertEqual(window.composerText, "No")
    }

    /// As the prompt does when it closes, and the window when it is hidden.
    func testTheMicrophoneClosesWithThePageThatIsDictatedInto() {
        prompt.composerText = "Please"
        controller.toggleDictation(into: prompt)
        controller.cancelDictation(into: window)
        XCTAssertTrue(microphone.isOn)
        controller.cancelDictation(into: prompt)
        XCTAssertFalse(microphone.isOn || controller.isDictating(into: prompt))
        XCTAssertEqual(prompt.composerText, "Please")
    }

    /// Before a word was heard, and with words that are for the window.
    func testEscapeAfterTheReleaseThrowsTheWordsAwayToo() async throws {
        let now = ContinuousClock.now
        controller.pressed(at: now)
        controller.released(at: now + .milliseconds(700))
        words = "and back"
        XCTAssertTrue(controller.escape())
        places.window = .init(turn: 1, hasFocus: true)
        try await hold("and back")
        XCTAssertEqual(controller.hold.phase, .speech)
        XCTAssertTrue(controller.escape())
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(moments, [.held, .thrownAway, .held, .handedOver, .thrownAway])
        XCTAssertEqual(controller.hold.phase, .cancelled)
        XCTAssertTrue(turns(prompt).isEmpty && turns(window).isEmpty)
        XCTAssertFalse(controller.escape())
    }

    func testReturnSendsTheLastWordsToo() async throws {
        words = "and back"
        controller.toggleDictation(into: window)
        await window.submit()
        try await untilAnswered(window, 1)
        XCTAssertEqual(turns(window)[0].prompt, "and back")
        XCTAssertEqual(window.composerText, "")
        // It was sent by hand, as any text in the field.
        XCTAssertEqual(voice.said, [])
    }

    func testAQuestionOnTheScreenIsAnswered() async throws {
        // Answered elsewhere meanwhile, so the words are a message to that conversation.
        window.composerText = "tell me of the ferry"
        await window.sendPrompt()
        try await untilAnswered(window, 1)
        places.window = .init(question: 1, turn: 1)
        try await hold("and back")
        try await untilAnswered(window, 2)
        XCTAssertEqual(moments, [.held, .handedOver])
        try await until("it is read") { voice.said == ["Back at five."] }
    }

    /// The daemon of this test knows of no question, as one that somebody has answered just now.
    func testAnAnswerThatIsNotTakenIsNotLost() async throws {
        window.composerText = "tell me of the ferry"
        await window.sendPrompt()
        try await untilAnswered(window, 1)
        var turn = try XCTUnwrap(turns(window).first)
        (turn.status, turn.pendingQuestion) = ("needs_attention", PendingQuestion(question: "Which one?"))
        // Else the page looks for the stream of that turn, and learns too early that nothing is asked.
        window.conversation.commands.attach = { _, _ in try await Task.sleep(for: .seconds(60)) }
        window.conversation.receive(.threadLoaded(ViewerThread(id: "thread-1", title: "T", turns: [turn])), stream: nil)
        XCTAssertEqual(window.conversation.waitingTurn, 1)
        places.window = .init(question: 1, turn: 1)
        try await hold("the early one")
        try await until("it is in the field") { window.composerText == "the early one" }
        XCTAssertTrue(toasts(window).contains { $0.hasPrefix(window.copy.composer.answerNotSent) })
        XCTAssertEqual(voice.said, [])
        XCTAssertEqual(moments, [.held, .handedOver])
    }

    func testTheMissingPermissionIsExplainedUntilItIsDeclined() {
        XCTAssertFalse(controller.lacksKey)
        for start in 1...3 {
            controller.start()
            // Only an answer counts, and not that it was shown.
            XCTAssertEqual(explained.count, min(start, 2))
            XCTAssertTrue(controller.lacksKey, "the window says so")
            if start == 2 { notNow() }
            controller.stop()
        }
    }
}
