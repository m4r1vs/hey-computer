import AVFoundation
import Foundation
import os
import Speech

/// Apple's dictation, in German and in English at the same time. It works without a network.
///
/// Each instance is for one hold. Making one takes some tenths of a second the first time, so the next
/// one is made right after a hold.
public final class DictationEar: Ear, @unchecked Sendable {
    public enum Problem: Error { case noModel }

    private static let format = AVAudioFormat(
        commonFormat: .pcmFormatInt16, sampleRate: Double(rate), channels: 1, interleaved: true
    )!
    public static let rate = 16_000
    /// Without it the last word is lost if the key goes up with it.
    private static let silence = [Int16](repeating: 0, count: rate * 300 / 1000)

    private let vocabulary: [String]
    private let choice: OSAllocatedUnfairLock<LanguageChoice>
    private let won: @Sendable (SpokenLanguage) -> Void
    private let sound: AsyncStream<AnalyzerInput>
    private let feed: AsyncStream<AnalyzerInput>.Continuation
    private let setup = OSAllocatedUnfairLock<Task<Analysis, any Error>?>(initialState: nil)
    private let readers = OSAllocatedUnfairLock<[Task<Void, any Error>]>(initialState: [])

    private struct Analysis: Sendable {
        let analyzer: SpeechAnalyzer
        let modules: [(language: SpokenLanguage, transcriber: DictationTranscriber)]
    }

    /// `last` is the language of the request before, and `won` is told the one of this.
    public init(vocabulary: [String], last: SpokenLanguage, won: @escaping @Sendable (SpokenLanguage) -> Void) {
        self.vocabulary = vocabulary
        self.won = won
        choice = OSAllocatedUnfairLock(initialState: LanguageChoice(last: last))
        (sound, feed) = AsyncStream.makeStream()
    }

    /// Those that this computer has a model of. `AssetInventory.status` says so only for languages that the
    /// app has reserved, and they work without that.
    public static func languages() async -> [SpokenLanguage] {
        let installed = Set(await DictationTranscriber.installedLocales.map { $0.identifier(.bcp47) })
        return SpokenLanguage.allCases.filter { installed.contains($0.locale.identifier(.bcp47)) }
    }

    public func prepare() async throws { _ = try await analysis() }

    private func analysis() async throws -> Analysis {
        try await setup.withLock { task in
            if let task { return task }
            let made = Task { [vocabulary] in try await Self.make(vocabulary) }
            task = made
            return made
        }.value
    }

    private static func make(_ vocabulary: [String]) async throws -> Analysis {
        var modules: [(language: SpokenLanguage, transcriber: DictationTranscriber)] = []
        // One language is better than none.
        for language in await languages() {
            let transcriber = DictationTranscriber(
                locale: language.locale, contentHints: [.shortForm], transcriptionOptions: [.punctuation],
                reportingOptions: [.volatileResults], attributeOptions: [.transcriptionConfidence]
            )
            modules.append((language, transcriber))
        }
        guard !modules.isEmpty else { throw Problem.noModel }
        let analyzer = SpeechAnalyzer(
            modules: modules.map(\.transcriber),
            options: .init(priority: .userInitiated, modelRetention: .processLifetime)
        )
        let context = AnalysisContext()
        context.contextualStrings = [.general: vocabulary]
        try await analyzer.setContext(context)
        try await analyzer.prepareToAnalyze(in: format)
        return Analysis(analyzer: analyzer, modules: modules)
    }

    public func listen(_ words: @escaping @Sendable (LiveWords) -> Void) async throws {
        let analysis = try await analysis()
        let tasks = analysis.modules.map { language, transcriber in
            Task { [choice] in
                for try await result in transcriber.results {
                    let text = String(result.text.characters), confidence = Self.confidence(of: result.text)
                    let (before, now) = choice.withLock { choice in
                        let before = choice.now
                        choice.take(text, isFinal: result.isFinal, confidence: confidence, from: language)
                        return (before, choice.now)
                    }
                    if let now, now != before { words(LiveWords(final: now.final, live: now.live)) }
                }
            }
        }
        readers.withLock { $0 = tasks }
        try await analysis.analyzer.start(inputSequence: sound)
    }

    public func hear(_ samples: [Int16]) {
        let count = AVAudioFrameCount(samples.count)
        guard count > 0, let buffer = AVAudioPCMBuffer(pcmFormat: Self.format, frameCapacity: count) else { return }
        buffer.frameLength = count
        samples.withUnsafeBufferPointer { buffer.int16ChannelData![0].update(from: $0.baseAddress!, count: samples.count) }
        feed.yield(AnalyzerInput(buffer: buffer))
    }

    public func finish() async throws -> String {
        hear(Self.silence)
        feed.finish()
        try await analysis().analyzer.finalizeAndFinishThroughEndOfInput()
        for reader in readers.withLock({ $0 }) { try await reader.value }
        guard let winner = choice.withLock({ $0.winner }) else { return "" }
        won(winner.language)
        return winner.text
    }

    public func cancel() async {
        feed.finish()
        // One that is being made is finished first. To stop that half way is not safe to rely on.
        await (try? analysis())?.analyzer.cancelAndFinishNow()
        readers.withLock { $0 }.forEach { $0.cancel() }
    }

    /// By letter, since one result can have several parts.
    private static func confidence(of text: AttributedString) -> Double? {
        var (sum, letters) = (0.0, 0.0)
        for run in text.runs {
            guard let confidence = run.transcriptionConfidence else { continue }
            let count = Double(text[run.range].characters.count)
            sum += confidence * count
            letters += count
        }
        return letters > 0 ? sum / letters : nil
    }
}
