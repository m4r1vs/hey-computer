import AVFoundation
import Foundation
import os
import Testing
@testable import ViewerVoice

/// The sound of files, made by the voices of macOS. Nothing is played and no microphone is opened.
private enum Clip {
    private static let made = OSAllocatedUnfairLock<[String: [Int16]]>(initialState: [:])

    static func of(_ text: String, voice: String) throws -> [Int16] {
        if let clip = made.withLock({ $0[text] }) { return clip }
        let file = FileManager.default.temporaryDirectory.appending(path: "hc-voice-\(UUID().uuidString).aiff")
        defer { try? FileManager.default.removeItem(at: file) }
        let say = Process()
        say.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        say.arguments = ["-v", voice, "-o", file.path, "--data-format=BEI16@16000", text]
        try say.run()
        say.waitUntilExit()
        let sound = try AVAudioFile(forReading: file, commonFormat: .pcmFormatInt16, interleaved: true)
        let buffer = AVAudioPCMBuffer(pcmFormat: sound.processingFormat, frameCapacity: AVAudioFrameCount(sound.length))!
        try sound.read(into: buffer)
        var samples = Array(UnsafeBufferPointer(start: buffer.int16ChannelData![0], count: Int(buffer.frameLength)))
        // Up to the last sound: a key goes up with it.
        while let last = samples.last, abs(Int(last)) < 300 { samples.removeLast() }
        let clip = samples
        made.withLock { $0[text] = clip }
        return clip
    }
}

/// A file as a microphone, as fast as somebody speaks.
private final class ClipSource: SoundSource {
    private let samples: [Int16]
    private let isOn = OSAllocatedUnfairLock(initialState: false)

    init(_ samples: [Int16]) { self.samples = samples }

    func start(_ take: @escaping @Sendable (SoundEvent) -> Void) {
        isOn.withLock { $0 = true }
        Task.detached { [samples, isOn] in
            let start = ContinuousClock.now
            for at in stride(from: 0, to: samples.count, by: 320) {
                guard isOn.withLock({ $0 }) else { return }
                take(.samples(Array(samples[at..<min(at + 320, samples.count)])))
                try? await Task.sleep(until: start + .milliseconds((at + 320) / 16), clock: .continuous)
            }
        }
    }

    func stop(_ done: @escaping @Sendable () -> Void) {
        isOn.withLock { $0 = false }
        done()
    }
}

@MainActor
@Suite(.serialized, .enabled("macOS has no speech models for both languages here") {
    await DictationEar.languages() == SpokenLanguage.allCases
})
struct SpeechTests {
    private final class Log { var events: [(HoldEvent.What, ContinuousClock.Instant)] = [] }

    /// Everything from the key down to the text.
    private func hold(
        _ text: String, voice: String, last: SpokenLanguage
    ) async throws -> (events: [HoldEvent.What], text: String, won: SpokenLanguage?, wait: Duration) {
        let samples = try Clip.of(text, voice: voice)
        let won = OSAllocatedUnfairLock<SpokenLanguage?>(initialState: nil)
        let listener = Listener(source: ClipSource(samples)) {
            DictationEar(vocabulary: Vocabulary.words, last: last) { language in won.withLock { $0 = language } }
        }
        listener.prepare()
        let log = Log()
        listener.begin(isKey: true) { log.events.append(($0.what, .now)) }
        try await Task.sleep(for: .milliseconds(samples.count / 16))
        let up = ContinuousClock.now
        listener.end()
        for _ in 0..<1000 {
            if case .text(let text)? = log.events.last?.0 {
                let wait = up.duration(to: log.events.last!.1)
                print("\(text) after \(wait)")
                return (log.events.map(\.0), text, won.withLock { $0 }, wait)
            }
            if case .failed? = log.events.last?.0 { break }
            try await Task.sleep(for: .milliseconds(5))
        }
        Issue.record("no text in \(log.events.map(\.0))")
        return ([], "", nil, .zero)
    }

    @Test func germanAndEnglishAreToldApart() async throws {
        for last in SpokenLanguage.allCases {
            let german = try await hold("Brauche ich heute einen Regenschirm?", voice: "Anna", last: last)
            #expect(german.text.contains("Regenschirm"))
            #expect(german.won == .de)
            let english = try await hold("Do I need an umbrella today?", voice: "Samantha", last: last)
            #expect(english.text.contains("umbrella today"))
            #expect(english.won == .en)
            #expect(english.wait < .seconds(2))
        }
    }

    @Test func wordsAndLoudnessComeWhileSomebodySpeaks() async throws {
        let events = try await hold(
            "Please move the meeting to Thursday and tell me when the train leaves.", voice: "Samantha", last: .en
        ).events
        let up = try #require(events.firstIndex { if case .up = $0 { true } else { false } })
        let before = events[..<up]
        #expect(events.first == .down)
        #expect(before.contains(.open))
        #expect(before.contains { if case .words(_, let live) = $0 { live.count > 10 } else { false } })
        let levels = before.compactMap { if case .level(let level) = $0 { level } else { nil } }
        #expect(levels.count > 20 && (levels.max() ?? 0) > 0.5 && (levels.min() ?? 1) >= 0)
    }

    @Test func aShortWordIsHeard() async throws {
        #expect(try await hold("Stop.", voice: "Samantha", last: .en).text.lowercased().contains("stop"))
    }

    @Test func silenceIsNoText() async throws {
        let ear = DictationEar(vocabulary: Vocabulary.words, last: .de) { _ in }
        try await ear.listen { _ in }
        ear.hear([Int16](repeating: 0, count: 16_000))
        #expect(try await ear.finish() == "")
    }

    @Test func anEarThatIsNotUsedCanBeThrownAway() async throws {
        let ear = DictationEar(vocabulary: [], last: .de) { _ in }
        try await ear.prepare()
        await ear.cancel()
        let other = DictationEar(vocabulary: [], last: .de) { _ in }
        await other.cancel()
    }
}

struct SampleConverterTests {
    /// A tone keeps its length, its pitch and its loudness, whatever the microphone gives.
    @Test(arguments: [(48_000.0, 1), (44_100, 2), (24_000, 1), (16_000, 1)])
    func soundIsMadeSmaller(_ rate: Double, _ channels: Int) throws {
        let format = try #require(AVAudioFormat(
            commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: AVAudioChannelCount(channels), interleaved: false
        ))
        let converter = try #require(SampleConverter(from: format))
        var samples: [Int16] = []
        let size = Int(rate / 50)
        for part in 0..<50 {
            let buffer = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(size)))
            buffer.frameLength = AVAudioFrameCount(size)
            for i in 0..<size {
                buffer.floatChannelData![0][i] = Float(sin(2 * .pi * 440 * Double(part * size + i) / rate) * 0.5)
            }
            samples += converter.convert(buffer)
        }
        #expect(abs(samples.count - 16_000) < 200)
        let rises = zip(samples, samples.dropFirst()).count { $0 < 0 && $1 >= 0 }
        #expect(abs(rises - 440) < 8)
        #expect(abs(Int(samples.max() ?? 0) - 16_384) < 600)
    }
}
