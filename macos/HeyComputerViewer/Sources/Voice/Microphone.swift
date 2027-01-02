import AVFoundation
import Foundation

/// The microphone that the system has chosen, open only between `start` and `stop`.
///
/// Touching the engine's input makes macOS ask for the permission. So nothing here does before it is given.
public final class Microphone: SoundSource, @unchecked Sendable {
    /// Everything about the engine happens here: starting it takes longer than a frame.
    private let queue = DispatchQueue(label: "io.github.m4r1vs.hey-computer-viewer.microphone", qos: .userInteractive)
    private var engine: AVAudioEngine?
    private var changes: (any NSObjectProtocol)?
    private var take: (@Sendable (SoundEvent) -> Void)?

    public init() {}

    public static var isAllowed: Bool { AVCaptureDevice.authorizationStatus(for: .audio) == .authorized }
    /// Nobody has been asked yet.
    public static var isUndecided: Bool { AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined }
    /// Shows the question of macOS.
    public static func ask() async -> Bool { await AVCaptureDevice.requestAccess(for: .audio) }

    /// Gets the engine ready, without the microphone being on.
    public func prepare() {
        queue.async { [self] in _ = try? ready() }
    }

    /// An engine that was made before the computer slept is not relied on.
    public func prepareAgain() {
        queue.async { [self] in
            guard take == nil else { return }
            drop()
            _ = try? ready()
        }
    }

    public func start(_ take: @escaping @Sendable (SoundEvent) -> Void) {
        queue.async { [self] in
            self.take = take
            run()
        }
    }

    public func stop(_ done: @escaping @Sendable () -> Void) {
        queue.async { [self] in
            take = nil
            if let engine {
                engine.stop()
                engine.inputNode.removeTap(onBus: 0)
                engine.prepare()
            }
            done()
        }
    }

    private struct NoInput: Error {}

    private func run() {
        guard let take else { return }
        do {
            let engine = try ready()
            try listen(on: engine, take)
            try engine.start()
        } catch {
            drop()
            take(.failed)
        }
    }

    private func ready() throws -> AVAudioEngine {
        if let engine {
            // After another microphone was chosen, it may not have said so yet, and ends the app if it is asked to listen.
            let input = engine.inputNode
            if input.inputFormat(forBus: 0).sampleRate == input.outputFormat(forBus: 0).sampleRate { return engine }
            drop()
        }
        guard Self.isAllowed else { throw NoInput() }
        let engine = AVAudioEngine()
        guard engine.inputNode.outputFormat(forBus: 0).sampleRate > 0 else { throw NoInput() }
        engine.prepare()
        changes = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in
            guard let self else { return }
            // Another microphone. The engine has stopped, and its formats are those of the old one.
            queue.async {
                self.drop()
                self.run()
            }
        }
        self.engine = engine
        return engine
    }

    private func drop() {
        if let changes { NotificationCenter.default.removeObserver(changes) }
        engine?.stop()
        (engine, changes) = (nil, nil)
    }

    private func listen(on engine: AVAudioEngine, _ take: @escaping @Sendable (SoundEvent) -> Void) throws {
        let input = engine.inputNode, format = input.outputFormat(forBus: 0)
        guard let converter = SampleConverter(from: format) else { throw NoInput() }
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: AVAudioFrameCount(format.sampleRate / 50), format: format) { buffer, _ in
            let samples = converter.convert(buffer)
            if !samples.isEmpty { take(.samples(samples)) }
        }
    }
}

/// To 16 kHz with one channel, as the recogniser wants it.
final class SampleConverter: @unchecked Sendable {
    private let converter: AVAudioConverter
    private let ratio: Double

    init?(from format: AVAudioFormat) {
        guard let wanted = AVAudioFormat(
            commonFormat: .pcmFormatInt16, sampleRate: Double(DictationEar.rate), channels: 1, interleaved: true
        ), let converter = AVAudioConverter(from: format, to: wanted) else { return nil }
        // The first one, not a mix: on some devices the others are not microphones.
        converter.channelMap = [0]
        self.converter = converter
        ratio = wanted.sampleRate / format.sampleRate
    }

    func convert(_ buffer: AVAudioPCMBuffer) -> [Int16] {
        let room = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 32
        guard let output = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: room) else { return [] }
        nonisolated(unsafe) var input: AVAudioPCMBuffer? = buffer
        var problem: NSError?
        let status = converter.convert(to: output, error: &problem) { _, status in
            defer { input = nil }
            status.pointee = input == nil ? .noDataNow : .haveData
            return input
        }
        guard status != .error, let samples = output.int16ChannelData else { return [] }
        return Array(UnsafeBufferPointer(start: samples[0], count: Int(output.frameLength)))
    }
}
