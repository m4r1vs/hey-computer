import Foundation
import ViewerShared
import ViewerVoice

/// Reads aloud the answers to what was spoken on this Mac, as they come.
///
/// The daemon speaks no answer that goes to a stream, and sends an answer that outlives its stream to
/// this Mac as a silent notification. So the app that asked by voice is the only one that speaks, and it
/// goes by turns and not by streams: the window and the prompt can follow the same one.
@MainActor
final class SpokenAnswers {
    /// Of one page's stream.
    private struct Stream {
        var turn: UInt64?
        var text = ""
        var hasCards = false
        /// It starts over, and what is known of it can come again.
        var before: String?
    }

    private struct Speech {
        /// What was there before it became ours, and what was said before Computer asked something back.
        /// Each of them is an utterance of its own.
        var base = ""
        /// Of the sentences after `base`.
        var said = 0
        /// It is known by a request only. What its stream has when we come to it is not for us.
        var waitsForText = false
        var isOver = false
        var isSilent = false
        var next: (text: String, isOver: Bool, isLast: Bool, hasCards: Bool)?
        var isWorking = false
    }

    struct Said: Equatable {
        var language: SpokenLanguage
        var sentences: [String]
    }

    /// `part` and the rest as the command `speakable` of the bridge has them.
    typealias Rule = @MainActor (_ text: String, _ part: String, _ isOver: Bool, _ hasCards: Bool) async -> Said?

    private let reader: Reader
    private let rule: Rule
    private let hasCards: @MainActor (_ turn: UInt64) async -> Bool
    private var streams: [String: Stream] = [:]
    private var speeches: [UInt64: Speech] = [:]
    private static let kept = 50

    init(reader: Reader, rule: @escaping Rule, hasCards: @escaping @MainActor (_ turn: UInt64) async -> Bool) {
        (self.reader, self.rule, self.hasCards) = (reader, rule, hasCards)
    }

    static func name(ofTurn turn: UInt64) -> String { "turn-\(turn)" }

    // MARK: What is asked for

    /// The turn goes on with something that was spoken, so what it says from now on is for the ear.
    func adopt(turn: UInt64) {
        var speech = Speech()
        let stream = streams.values.first { $0.turn == turn }
        speech.base = stream?.text ?? ""
        speech.waitsForText = stream == nil
        speech.isWorking = speeches[turn]?.isWorking ?? false
        speeches[turn] = speech
        forgetOld()
    }

    /// Somebody wants to hear this answer, whoever asked for it. A second time stops it. False if there is
    /// nothing in it to say.
    func toggle(turn: UInt64, text: String) async -> Bool {
        let name = Self.name(ofTurn: turn), wasReading = reader.reading == name
        silence()
        if wasReading { return true }
        guard let said = await rule(text, "all", true, false), !said.sentences.isEmpty else { return false }
        reader.read(said.sentences, in: said.language, of: name, isWhole: true)
        return true
    }

    /// For good: what still comes of these answers is not read either.
    func silence() {
        for turn in speeches.keys { speeches[turn]?.isSilent = true }
        reader.stop()
    }

    // MARK: What comes

    /// `page` is the one of the two that has the stream, which number theirs each for itself.
    func take(_ event: BridgeEvent, from page: String) {
        guard let id = event.streamId, let data = event.data else { return }
        let key = "\(page)/\(event.bridge)/\(id)"
        let turn = data["turnId"]?.uint64Value
        var stream = streams[key] ?? Stream()
        if let turn { stream.turn = turn }
        defer {
            let ends = ["stream_done", "stream_error", "stream_taken", "stream_attach_ended"].contains(event.event)
            streams[key] = ends ? nil : stream
        }
        if let turn, data["spoken"]?.boolValue == true, speeches[turn] == nil, event.event != "stream_taken" {
            speeches[turn] = Speech()
            forgetOld()
        }
        switch event.event {
        case "stream_snapshot":
            stream.text = data["markdown"]?.stringValue ?? ""
            stream.hasCards = data["widgets"]?.arrayValue?.isEmpty == false
            if let turn, speeches[turn]?.waitsForText == true {
                speeches[turn]?.base = stream.text
                speeches[turn]?.waitsForText = false
            }
            speak(stream)
        case "stream_chunk":
            let delta = data["delta"]?.stringValue ?? ""
            stream.text += delta
            if let before = stream.before, !before.hasPrefix(stream.text) {
                stream.before = nil
                // Another answer took the place of the one that was being read.
                if !stream.text.hasPrefix(before) { startOver(stream.turn) }
            }
            if stream.before == nil { speak(stream) }
        case "stream_widget":
            stream.hasCards = true
        case "stream_reset":
            stream.before = stream.before ?? stream.text
            (stream.text, stream.hasCards) = ("", false)
        case "stream_question":
            // It waits, so the sentence at the end will not grow.
            speak(stream, isOver: true)
        case "stream_done":
            let whole = data["markdown"]?.stringValue ?? ""
            // It can begin in another way than what was sent, and then it does not tell what is new.
            if !whole.isEmpty, whole.hasPrefix(turn.flatMap { speeches[$0]?.base } ?? "") { stream.text = whole }
            stream.hasCards = stream.hasCards || data["widgets"]?.arrayValue?.isEmpty == false
            speak(stream, isOver: true, isLast: true)
        case "stream_error":
            // One that broke off can still end in a notification.
            end(stream.turn, forGood: data["connectionLost"]?.boolValue != true)
        case "stream_taken":
            if data["spoken"]?.boolValue == true, let taker = data["takenBy"]?.uint64Value {
                if let turn, turn != taker { end(turn) }
                adopt(turn: taker)
            }
        default: break
        }
    }

    /// A turn that nobody follows any more ends in a notification, which does not tell of its cards.
    func take(_ notification: PresentNotificationRequest) {
        guard let turn = notification.turnId, notification.kind.lowercased() == "completion",
              let speech = speeches[turn], !speech.isOver, !speech.isSilent
        else { return }
        Task { speak(turn, notification.fullText, isOver: true, isLast: true, hasCards: await hasCards(turn)) }
    }

    // MARK: Saying it

    private func speak(_ stream: Stream, isOver: Bool = false, isLast: Bool = false) {
        guard let turn = stream.turn else { return }
        speak(turn, stream.text, isOver: isOver, isLast: isLast, hasCards: stream.hasCards)
    }

    private func speak(_ turn: UInt64, _ text: String, isOver: Bool, isLast: Bool, hasCards: Bool) {
        guard let speech = speeches[turn], !speech.isOver, !speech.isSilent else { return }
        if let next = speech.next, next.isOver, !isOver { return }
        speeches[turn]?.next = (text, isOver, isLast, hasCards)
        guard !speech.isWorking else { return }
        speeches[turn]?.isWorking = true
        Task { await work(on: turn) }
    }

    /// The newest text only: many words come while the bridge looks at some.
    private func work(on turn: UInt64) async {
        while let next = speeches[turn]?.next, let base = speeches[turn]?.base {
            speeches[turn]?.next = nil
            // An answer that has lost its beginning on the way is not read from somewhere, but it ends.
            let said = next.text.hasPrefix(base)
                ? await rule(String(next.text.dropFirst(base.count)), "spoken", next.isOver, next.hasCards) : nil
            // It can have been silenced, or have become another one.
            guard let speech = speeches[turn], !speech.isSilent, !speech.isOver, speech.base == base else { continue }
            let new = (said?.sentences ?? []).dropFirst(speech.said)
            speeches[turn]?.said += new.count
            if next.isOver {
                speeches[turn]?.base = next.text
                speeches[turn]?.said = 0
            }
            if next.isLast { speeches[turn]?.isOver = true }
            reader.read(Array(new), in: said?.language ?? .en, of: Self.name(ofTurn: turn), isWhole: next.isOver)
        }
        speeches[turn]?.isWorking = false
    }

    private func startOver(_ turn: UInt64?) {
        guard let turn, let speech = speeches[turn], !speech.isOver, !speech.isSilent else { return }
        speeches[turn]?.base = ""
        speeches[turn]?.said = 0
        if reader.reading == Self.name(ofTurn: turn) { reader.stop() }
    }

    private func end(_ turn: UInt64?, forGood: Bool = true) {
        guard let turn, speeches[turn] != nil else { return }
        if forGood { speeches[turn]?.isOver = true }
        reader.read([], in: .en, of: Self.name(ofTurn: turn), isWhole: true)
    }

    /// Turns count up.
    private func forgetOld() {
        while speeches.count > Self.kept, let oldest = speeches.keys.min() { speeches[oldest] = nil }
    }
}
