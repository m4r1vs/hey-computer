import Foundation

/// How loud somebody speaks, as a number to draw.
struct Loudness {
    /// A quiet room is 0, and a voice close to the microphone 1.
    static let quiet = -50.0, loud = -14.0
    static let interval: Duration = .milliseconds(34)

    private var last: ContinuousClock.Instant?
    private var peak = 0.0
    private var shown = 0.0

    /// Of 1 as the loudest sound that a sample can hold.
    static func level(of samples: [Int16]) -> Double {
        guard !samples.isEmpty else { return 0 }
        let sum = samples.reduce(0.0) { $0 + Double($1) * Double($1) }
        let db = 10 * log10(max(sum / Double(samples.count), 1) / (32768 * 32768))
        return min(max((db - quiet) / (loud - quiet), 0), 1)
    }

    /// Nil while the last one is too new. It rises at once and falls slowly, as meters do.
    mutating func take(_ samples: [Int16], at time: ContinuousClock.Instant) -> Double? {
        peak = max(peak, Self.level(of: samples))
        if let last, last.duration(to: time) < Self.interval { return nil }
        last = time
        shown = max(peak, shown * 0.8)
        peak = 0
        return shown
    }
}
