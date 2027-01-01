import AVFoundation
import Foundation
import Observation

/// Says one sentence after the other. Of the real one see `SystemVoice`.
@MainActor
public protocol Voice: AnyObject {
    /// `done` is called once, also when it was stopped.
    func say(_ sentence: String, in language: SpokenLanguage, done: @escaping @MainActor () -> Void)
    func stop()
}

/// Reads one answer aloud. Another one takes its place.
@MainActor
@Observable
public final class Reader {
    /// What is read, by the name that `read` got.
    public private(set) var reading: String?
    @ObservationIgnored private let voice: any Voice
    /// A sentence is being said, or comes next. Not so while the answer is still being written.
    public var isSpeaking: Bool { waiting > 0 }
    private var waiting = 0
    @ObservationIgnored private var isWhole = true
    @ObservationIgnored private var number = 0

    public init(voice: any Voice) { self.voice = voice }

    /// These follow what was given for the same `name`, as long as that is being read. `isWhole` says that
    /// no more of it comes.
    public func read(_ sentences: [String], in language: SpokenLanguage, of name: String, isWhole: Bool) {
        if reading != name {
            guard !sentences.isEmpty else { return }
            stop()
            reading = name
        }
        self.isWhole = isWhole
        waiting += sentences.count
        let number = number
        for sentence in sentences {
            voice.say(sentence, in: language) { [weak self] in
                guard let self, self.number == number else { return }
                self.waiting -= 1
                self.endIfDone()
            }
        }
        endIfDone()
    }

    public func stop() {
        guard reading != nil else { return }
        number += 1
        (reading, waiting, isWhole) = (nil, 0, true)
        voice.stop()
    }

    private func endIfDone() {
        if waiting == 0, isWhole { reading = nil }
    }
}

/// The voices of macOS.
@MainActor
public final class SystemVoice: NSObject, Voice {
    private let synthesizer = AVSpeechSynthesizer()
    private var ends: [ObjectIdentifier: @MainActor () -> Void] = [:]
    private var voices: [SpokenLanguage: AVSpeechSynthesisVoice] = [:]

    override public init() {
        super.init()
        synthesizer.delegate = self
    }

    public func say(_ sentence: String, in language: SpokenLanguage, done: @escaping @MainActor () -> Void) {
        let utterance = utterance(sentence, in: language)
        ends[ObjectIdentifier(utterance)] = done
        synthesizer.speak(utterance)
    }

    public func stop() { synthesizer.stopSpeaking(at: .immediate) }

    func utterance(_ sentence: String, in language: SpokenLanguage) -> AVSpeechUtterance {
        let utterance = AVSpeechUtterance(string: sentence)
        utterance.voice = voices[language] ?? Self.voice(for: language)
        voices[language] = utterance.voice
        return utterance
    }

    /// The one that the system has for the language, unless a better one was downloaded.
    static func voice(for language: SpokenLanguage) -> AVSpeechSynthesisVoice? {
        let code = language.locale.identifier(.bcp47)
        let usual = AVSpeechSynthesisVoice(language: code)
        let best = AVSpeechSynthesisVoice.speechVoices()
            .filter { $0.language == code && $0.voiceTraits.isDisjoint(with: [.isNoveltyVoice, .isPersonalVoice]) }
            .max { $0.quality.rawValue < $1.quality.rawValue }
        guard let usual else { return best }
        return best.map { $0.quality.rawValue > usual.quality.rawValue ? $0 : usual }
    }

    private func ended(_ id: ObjectIdentifier) { ends.removeValue(forKey: id)?() }
}

extension SystemVoice: AVSpeechSynthesizerDelegate {
    nonisolated public func speechSynthesizer(_: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        let id = ObjectIdentifier(utterance)
        Task { @MainActor in ended(id) }
    }

    nonisolated public func speechSynthesizer(_: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        let id = ObjectIdentifier(utterance)
        Task { @MainActor in ended(id) }
    }
}
