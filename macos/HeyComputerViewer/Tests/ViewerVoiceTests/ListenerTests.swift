import Foundation
import os
import Testing
@testable import ViewerVoice

/// A microphone that gives what it is told to.
private final class FakeSource: SoundSource {
    private struct State {
        var take: (@Sendable (SoundEvent) -> Void)?
        var starts = 0
        var stops = 0
    }

    private let state = OSAllocatedUnfairLock<State>(initialState: State())

    func start(_ take: @escaping @Sendable (SoundEvent) -> Void) {
        state.withLock {
            $0.take = take
            $0.starts += 1
        }
    }

    func stop(_ done: @escaping @Sendable () -> Void) {
        state.withLock {
            $0.take = nil
            $0.stops += 1
        }
        done()
    }

    func give(_ event: SoundEvent) { state.withLock { $0.take }?(event) }
    var isOn: Bool { state.withLock { $0.take != nil } }
    var calls: (starts: Int, stops: Int) { state.withLock { ($0.starts, $0.stops) } }
}

private final class FakeEar: Ear {
    struct Deaf: Error {}

    struct State {
        var words: (@Sendable (LiveWords) -> Void)?
        var heard = 0
        var isCancelled = false
        var text: String?
        var hangs = false
    }

    let state: OSAllocatedUnfairLock<State>

    init(text: String?) { state = OSAllocatedUnfairLock(initialState: State(text: text)) }

    func prepare() async throws {}
    func listen(_ words: @escaping @Sendable (LiveWords) -> Void) async throws { state.withLock { $0.words = words } }
    func hear(_ samples: [Int16]) { state.withLock { $0.heard += samples.count } }
    func finish() async throws -> String {
        guard let text = state.withLock({ $0.text }) else { throw Deaf() }
        return text
    }
    func cancel() async { state.withLock { $0.isCancelled = true } }
    func say(_ words: String) { state.withLock { $0.words }?(LiveWords(final: "", live: words)) }
}

@MainActor
struct ListenerTests {
    private let source = FakeSource()
    private final class Log { var events: [HoldEvent] = []; var ears: [FakeEar] = [] }
    private let log = Log()

    private func listener(_ text: String?) -> Listener {
        let log = log
        return Listener(source: source) {
            let ear = FakeEar(text: text)
            log.ears.append(ear)
            return ear
        }
    }

    private func wait(_ what: String, for condition: () -> Bool) async throws {
        for _ in 0..<400 where !condition() { try await Task.sleep(for: .milliseconds(5)) }
        #expect(condition(), "\(what), got \(log.events)")
    }

    private var whats: [HoldEvent.What] {
        log.events.map(\.what).filter { if case .level = $0 { false } else { true } }
    }

    private let start = ContinuousClock.now

    @Test func wordsMakeItSpeechAtOnce() async throws {
        let listener = listener("Do I need an umbrella?")
        listener.begin(isKey: true, at: start) { log.events.append($0) }
        #expect(whats == [.down])
        source.give(.samples([1000, -1000]))
        source.give(.samples([1000, -1000]))
        try await wait("open") { whats.contains(.open) }
        log.ears[0].say("Do I")
        try await wait("words") { whats.count == 3 }
        listener.end(at: start + .milliseconds(640))
        // At once, before the recogniser is done.
        #expect(whats == [.down, .open, .words(final: "", live: "Do I"), .up(.speech, heldMs: 640, voiceMs: nil)])
        try await wait("text") { whats.last == .text("Do I need an umbrella?") }
        #expect(!source.isOn && !listener.isListening)
        #expect(log.ears[0].state.withLock { $0.heard } == 4)
        // Ready for the next.
        #expect(log.ears.count == 2)
        #expect(Set(log.events.map(\.id)) == [1])
    }

    @Test func aShortOneIsATapWhateverWasHeard() async throws {
        let listener = listener("And")
        listener.begin(isKey: true, at: start) { log.events.append($0) }
        try await wait("listening") { log.ears[0].state.withLock { $0.words != nil } }
        log.ears[0].say("And")
        try await wait("words") { whats.count == 2 }
        listener.end(at: start + .milliseconds(299))
        #expect(whats.last == .up(.tap, heldMs: 299, voiceMs: nil))
        try await wait("thrown away") { log.ears[0].state.withLock { $0.isCancelled } }
        #expect(!source.isOn)
        #expect(whats.count == 3)
    }

    @Test func aLongOneWithoutAWordIsATap() async throws {
        let listener = listener("")
        listener.begin(isKey: true, at: start) { log.events.append($0) }
        listener.end(at: start + .milliseconds(900))
        try await wait("verdict") { whats.last == .up(.tap, heldMs: 900, voiceMs: nil) }
        try await Task.sleep(for: .milliseconds(20))
        #expect(whats.count == 2)
    }

    /// The last words come only when the recogniser is done.
    @Test func wordsThatComeAtTheEndMakeItSpeechToo() async throws {
        let listener = listener("Stop.")
        listener.begin(isKey: true, at: start) { log.events.append($0) }
        listener.end(at: start + .milliseconds(400))
        try await wait("text") { whats.last == .text("Stop.") }
        #expect(whats == [.down, .up(.speech, heldMs: 400, voiceMs: nil), .text("Stop.")])
    }

    @Test func dictationIsNeverATap() async throws {
        let listener = listener("")
        listener.begin(isKey: false, at: start) { log.events.append($0) }
        listener.end(at: start + .milliseconds(100))
        try await wait("text") { whats == [.down, .up(.speech, heldMs: 100, voiceMs: nil), .text("")] }
    }

    @Test func cancelledWordsGoNowhere() async throws {
        let listener = listener("Forget it")
        listener.begin(isKey: true, at: start) { log.events.append($0) }
        listener.cancel()
        listener.cancel()
        listener.end()
        #expect(whats == [.down, .cancelled])
        try await wait("thrown away") { log.ears[0].state.withLock { $0.isCancelled } }
        #expect(!source.isOn && source.calls.stops == 1)
    }

    @Test func aMicrophoneThatDoesNotOpenIsAFailure() async throws {
        let listener = listener("")
        listener.begin(isKey: true) { log.events.append($0) }
        source.give(.failed)
        try await wait("failure") { whats == [.down, .failed(.microphone)] }
        #expect(!listener.isListening && !source.isOn)
        listener.end()
        #expect(whats.count == 2)
    }

    /// The text field opens without the permission for the microphone as well.
    @Test func aTapNeedsNoMicrophone() async throws {
        let listener = listener("")
        // It begins in a minute, so that a busy computer does not make it a long one.
        let began = ContinuousClock.now + .seconds(60)
        listener.begin(isKey: true, at: began) { log.events.append($0) }
        source.give(.failed)
        await withCheckedContinuation { done in DispatchQueue.main.async { done.resume() } }
        #expect(whats == [.down])
        listener.end(at: began + .milliseconds(120))
        #expect(whats == [.down, .up(.tap, heldMs: 120, voiceMs: nil)])
    }

    @Test func aRecogniserThatFailsSaysSoAndTheNextHoldGetsANewOne() async throws {
        let listener = listener(nil)
        listener.begin(isKey: true, at: start) { log.events.append($0) }
        listener.end(at: start + .seconds(1))
        try await wait("failure") { whats == [.down, .failed(.transcription)] }
        try await wait("a new one") { log.ears.count == 2 }
    }

    @Test func itEndsByItselfAndSendsWhatWasSaid() async throws {
        let listener = listener("A long story")
        listener.begin(isKey: true, longest: .milliseconds(400)) { log.events.append($0) }
        try await wait("text") { whats.last == .text("A long story") }
        #expect(!source.isOn)
    }

    /// The button in the composer is on, and somebody holds the key.
    @Test func aSecondOneEndsTheFirstWithItsWords() async throws {
        let listener = listener("One")
        listener.begin(isKey: false, at: start) { log.events.append($0) }
        listener.begin(isKey: true, at: start + .seconds(1)) { log.events.append($0) }
        #expect(source.isOn)
        try await wait("text of the first") { log.events.contains { $0 == HoldEvent(id: 1, what: .text("One")) } }
        #expect(log.events.contains(HoldEvent(id: 2, what: .down)))
        #expect(listener.isListening)
        listener.cancel()
    }
}
