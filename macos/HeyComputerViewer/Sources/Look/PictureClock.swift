import AppKit

/// Says when a view needs its next picture, and how much time has passed since the last one. It sleeps while
/// nothing moves, and in a window that nobody sees.
@MainActor
final class PictureClock: NSObject {
    private weak var view: NSView?
    /// How many seconds the next picture has time.
    private let pace: () -> Double
    private let advance: (Double) -> Void
    private var frames: CADisplayLink?
    private var wake: Timer?
    private var last: Double?
    /// A test says itself how much time has passed.
    static var isStopped = false

    init(view: NSView, pace: @escaping () -> Double, advance: @escaping (Double) -> Void) {
        (self.view, self.pace, self.advance) = (view, pace, advance)
    }

    func follow(_ window: NSWindow?) {
        NotificationCenter.default.removeObserver(self)
        if let window {
            NotificationCenter.default.addObserver(
                self, selector: #selector(schedule), name: NSWindow.didChangeOcclusionStateNotification, object: window
            )
        }
        stop()
        schedule()
    }

    private func stop() {
        frames?.invalidate()
        wake?.invalidate()
        (frames, wake, last) = (nil, nil, nil)
    }

    /// To be called after everything that changes the pace.
    @objc func schedule() {
        guard let view, view.window?.occlusionState.contains(.visible) == true, !Self.isStopped else { return stop() }
        let pace = pace()
        if last == nil { last = CACurrentMediaTime() }
        guard pace <= 0.1 else {
            frames?.invalidate()
            frames = nil
            wake?.invalidate()
            wake = nil
            guard pace.isFinite else { return last = nil }
            let timer = Timer(timeInterval: pace, repeats: false) { [weak self] _ in MainActor.assumeIsolated { self?.tick() } }
            RunLoop.main.add(timer, forMode: .common)
            return wake = timer
        }
        wake?.invalidate()
        wake = nil
        if frames == nil {
            frames = view.displayLink(target: self, selector: #selector(tick))
            frames?.add(to: .main, forMode: .common)
        }
        let rate: Float = pace < 0.01 ? 120 : pace < 0.02 ? 60 : pace < 0.05 ? 30 : pace < 0.09 ? 15 : 10
        if frames?.preferredFrameRateRange.preferred != rate {
            frames?.preferredFrameRateRange = CAFrameRateRange(minimum: min(rate, 60), maximum: rate, preferred: rate)
        }
    }

    @objc private func tick() {
        let now = frames?.targetTimestamp ?? CACurrentMediaTime()
        // After a sleep of the computer there is nothing to catch up with.
        let passed = max(0, min(30, now - (last ?? now)))
        last = now
        advance(passed)
        schedule()
    }
}
