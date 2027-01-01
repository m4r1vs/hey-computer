import AVFoundation
import Foundation
import Testing
@testable import ViewerVoice

@MainActor
private final class FakeVoice: Voice {
    private(set) var said: [String] = []
    private(set) var stops = 0
    private var ends: [@MainActor () -> Void] = []

    func say(_ sentence: String, in language: SpokenLanguage, done: @escaping @MainActor () -> Void) {
        said.append(sentence)
        ends.append(done)
    }

    func stop() {
        stops += 1
        // As macOS does it, which tells of each that it was cancelled.
        let all = ends
        ends = []
        for end in all { end() }
    }

    func endOne() { if !ends.isEmpty { ends.removeFirst()() } }
}

@MainActor
struct ReaderTests {
    private let voice = FakeVoice()

    @Test func anAnswerIsReadAsItComes() {
        let reader = Reader(voice: voice)
        reader.read([], in: .en, of: "1", isWhole: false)
        #expect(reader.reading == nil)
        reader.read(["One."], in: .en, of: "1", isWhole: false)
        #expect(reader.reading == "1")
        voice.endOne()
        // More of it may come.
        #expect(reader.reading == "1")
        reader.read(["Two."], in: .en, of: "1", isWhole: true)
        #expect(reader.reading == "1")
        voice.endOne()
        #expect(reader.reading == nil)
        #expect(voice.said == ["One.", "Two."])
    }

    @Test func anEndWithoutWordsEndsIt() {
        let reader = Reader(voice: voice)
        reader.read(["One."], in: .en, of: "1", isWhole: false)
        voice.endOne()
        reader.read([], in: .en, of: "1", isWhole: true)
        #expect(reader.reading == nil)
    }

    @Test func anotherAnswerTakesItsPlace() {
        let reader = Reader(voice: voice)
        reader.read(["One.", "Two."], in: .en, of: "1", isWhole: true)
        reader.read(["Drei."], in: .de, of: "2", isWhole: true)
        #expect(voice.stops == 1)
        // What was cancelled says so late, and is not counted for this one.
        #expect(reader.reading == "2")
        reader.stop()
        #expect(reader.reading == nil && voice.stops == 2)
        reader.stop()
        #expect(voice.stops == 2)
    }

    /// Into a buffer, not to the speakers.
    @Test(arguments: [(SpokenLanguage.de, "Es regnet heute nicht."), (.en, "It will not rain today.")])
    func theSystemHasAVoiceForBothLanguages(_ language: SpokenLanguage, _ text: String) async throws {
        let utterance = SystemVoice().utterance(text, in: language)
        let chosen = try #require(utterance.voice)
        #expect(chosen.language == language.locale.identifier(.bcp47))
        #expect(chosen.voiceTraits.isDisjoint(with: [.isNoveltyVoice, .isPersonalVoice]))
        let synthesizer = AVSpeechSynthesizer()
        let (buffers, buffer) = AsyncStream<Double>.makeStream()
        synthesizer.write(utterance) { sound in
            guard let sound = sound as? AVAudioPCMBuffer, sound.frameLength > 0 else {
                buffer.finish()
                return
            }
            buffer.yield(Double(sound.frameLength) / sound.format.sampleRate)
        }
        var seconds = 0.0
        for await part in buffers { seconds += part }
        #expect(seconds > 0.8 && seconds < 5)
    }

    @Test func theSoundsHaveOneSwitch() throws {
        let name = "hc-voice-\(UUID().uuidString)"
        let settings = try #require(UserDefaults(suiteName: name))
        defer { settings.removePersistentDomain(forName: name) }
        let sounds = Sounds(settings: settings) { _ in nil }
        #expect(sounds.isOn)
        sounds.isOn = false
        #expect(!Sounds(settings: settings) { _ in nil }.isOn)
        #expect(Sounds.Name.allCases.map(\.path) == ["sounds/listen.wav", "sounds/sent.wav"])
        // No file, no sound, no crash.
        sounds.isOn = true
        sounds.play(.sent)
    }
}
