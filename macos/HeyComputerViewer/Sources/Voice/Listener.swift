import Foundation

/// Listens while a key is held, or while somebody dictates. Of several that ask, one gets the microphone.
@MainActor
public final class Listener {
    public typealias Handler = @MainActor (HoldEvent) -> Void

    @MainActor
    private final class Hold {
        let id: Int
        let began: ContinuousClock.Instant
        /// With a key. Then a short one, and one without a word, is a tap.
        let isKey: Bool
        let ear: any Ear
        let handler: Handler
        var limit: Task<Void, Never>?
        var listening: Task<Void, any Error>?
        var loudness = Loudness()
        var isOpen = false
        var hasWords = false
        /// The verdict is out.
        var isOver = false
        /// Nobody wants its words any more.
        var isCancelled = false

        init(id: Int, began: ContinuousClock.Instant, isKey: Bool, ear: any Ear, handler: @escaping Handler) {
            (self.id, self.began, self.isKey, self.ear, self.handler) = (id, began, isKey, ear, handler)
        }

        func tell(_ what: HoldEvent.What) { handler(HoldEvent(id: id, what: what)) }
    }

    /// For the key. It may lie under something.
    public static let longest: Duration = .seconds(60)
    /// After the key is up. It takes a third of a second and half a second at most.
    private static let patience: Duration = .seconds(4)

    private let source: any SoundSource
    private let makeEar: () -> any Ear
    private var hold: Hold?
    /// The newest one whose key is up, while its last words are being worked out.
    private var finishing: Hold?
    private var next: (any Ear)?
    private var count = 0

    public init(source: any SoundSource, makeEar: @escaping () -> any Ear) {
        (self.source, self.makeEar) = (source, makeEar)
    }

    public var isListening: Bool { hold != nil }

    /// So that the next hold does not wait for the recogniser.
    public func prepare() {
        guard next == nil else { return }
        let ear = makeEar()
        next = ear
        Task { [weak self] in
            do { try await ear.prepare() } catch {
                // The next hold tries again, and says if it fails.
                if let self, self.next === ear { self.next = nil }
            }
        }
    }

    /// One that was made before the computer slept is not relied on.
    public func prepareAgain() {
        let old = next
        next = nil
        if let old { Task { await old.cancel() } }
        prepare()
    }

    /// Whatever listens now ends, with its words.
    public func begin(
        isKey: Bool, at time: ContinuousClock.Instant = .now, longest: Duration = Listener.longest,
        _ handler: @escaping Handler
    ) {
        end(at: time)
        count += 1
        let hold = Hold(id: count, began: time, isKey: isKey, ear: next ?? makeEar(), handler: handler)
        next = nil
        self.hold = hold
        hold.tell(.down)
        let ear = hold.ear
        source.start { [weak self] event in
            if case .samples(let samples) = event { ear.hear(samples) }
            Self.onMain { self?.take(event, of: hold) }
        }
        hold.listening = Task { [weak self] in
            try await ear.listen { words in
                Self.onMain { self?.take(words, of: hold) }
            }
        }
        hold.limit = Task { [weak self] in
            try? await Task.sleep(for: longest)
            guard !Task.isCancelled, let self, self.hold === hold else { return }
            self.end()
        }
    }

    /// The key is up, or the button pressed again.
    public func end(at time: ContinuousClock.Instant = .now) {
        guard let hold = letGo() else { return }
        if hold.isKey, hold.began.duration(to: time) < HoldVerdict.shortest {
            source.stop {}
            judge(hold, .tap)
            drop(hold.ear)
            return
        }
        // Words are on the screen already, so the answer to "tap or not" need not wait.
        if hold.hasWords || !hold.isKey { judge(hold, .speech) }
        finishing = hold
        source.stop { [weak self] in
            Task { @MainActor in await self?.finish(hold) }
        }
    }

    /// Also when the key is up already, until the text is there.
    public func cancel() {
        guard let hold = letGo() ?? finishing else { return }
        finishing = nil
        source.stop {}
        (hold.isOver, hold.isCancelled) = (true, true)
        hold.tell(.cancelled)
        drop(hold.ear)
    }

    private func letGo() -> Hold? {
        defer { hold = nil }
        hold?.limit?.cancel()
        return hold
    }

    private func judge(_ hold: Hold, _ verdict: HoldVerdict) {
        hold.isOver = true
        hold.tell(.up(verdict))
    }

    private func finish(_ hold: Hold) async {
        let ear = hold.ear, listening = hold.listening
        let text: String?
        do {
            text = try await Self.atMost(Self.patience) {
                try await listening?.value
                return try await ear.finish()
            }
        } catch {
            text = nil
        }
        if finishing === hold { finishing = nil }
        guard !hold.isCancelled else { return }
        if let text {
            if !hold.isOver { judge(hold, text.isEmpty ? .tap : .speech) }
            if !(text.isEmpty && hold.isKey && !hold.hasWords) { hold.tell(.text(text)) }
            prepare()
        } else {
            hold.isOver = true
            hold.tell(.failed(.transcription))
            drop(ear)
        }
    }

    private func take(_ event: SoundEvent, of hold: Hold) {
        guard self.hold === hold else { return }
        switch event {
        case .samples(let samples):
            if !hold.isOpen {
                hold.isOpen = true
                hold.tell(.open)
            }
            if let level = hold.loudness.take(samples, at: .now) { hold.tell(.level(level)) }
        case .failed:
            let early = hold.isKey ? HoldVerdict.shortest - hold.began.duration(to: .now) : .zero
            guard early > .zero else { return fail(hold) }
            // A tap needs no microphone, and it can still become one.
            Task { [weak self] in
                try? await Task.sleep(for: early)
                self?.fail(hold)
            }
        }
    }

    private func fail(_ hold: Hold) {
        guard self.hold === hold else { return }
        _ = letGo()
        source.stop {}
        hold.tell(.failed(.microphone))
        drop(hold.ear)
    }

    private func take(_ words: LiveWords, of hold: Hold) {
        // The last ones come as the text.
        guard self.hold === hold else { return }
        hold.hasWords = true
        hold.tell(.words(final: words.final, live: words.live))
    }

    private func drop(_ ear: any Ear) {
        Task {
            await ear.cancel()
            self.prepare()
        }
    }

    /// In order, which tasks do not promise.
    nonisolated private static func onMain(_ work: @escaping @MainActor () -> Void) {
        DispatchQueue.main.async { MainActor.assumeIsolated(work) }
    }

    private struct TookTooLong: Error {}

    private static func atMost(
        _ time: Duration, _ work: @escaping @Sendable () async throws -> String
    ) async throws -> String {
        // Not a group: that waits for its tasks, also for one that does not end.
        let (results, result) = AsyncThrowingStream<String, any Error>.makeStream()
        let works = Task {
            do {
                result.yield(try await work())
                result.finish()
            } catch {
                result.finish(throwing: error)
            }
        }
        let waits = Task {
            try await Task.sleep(for: time)
            result.finish(throwing: TookTooLong())
        }
        defer {
            works.cancel()
            waits.cancel()
        }
        for try await text in results { return text }
        throw TookTooLong()
    }
}
