import Foundation

/// How the wave of a running turn moves: the `wave` of `assets/turn.json`, which the Android app and
/// the desktop viewers read as well. What the wave is made of is the matter of each app.
public struct WaveMotion: Decodable, Equatable, Sendable {
    public struct Jump: Decodable, Equatable, Sendable {
        public let height: Double
        public let velocity: Double
        public let damping: Double
        public let stiffness: Double

        /// The way of a spring back to 0, in units of `height`, `seconds` after a push that met it at `start`.
        public func lift(after seconds: Double, from start: Double = 0) -> Double {
            guard seconds >= 0 else { return 0 }
            let pull = stiffness.squareRoot()
            let decay = damping * pull
            let pace = pull * (1 - damping * damping).squareRoot()
            let push = (velocity + decay * start) / pace
            return exp(-decay * seconds) * (start * cos(pace * seconds) + push * sin(pace * seconds))
        }
    }

    public let startMs: Double
    public let crossingMs: Double
    public let jump: Jump

    public init(turnLook data: Data) throws {
        struct Look: Decodable { let wave: WaveMotion }
        self = try JSONDecoder().decode(Look.self, from: data).wave
    }

    /// How far the crest has come, from 0 to 1 and back. It is slower at the ends, where it turns.
    public func crossing(at seconds: Double) -> Double {
        (1 - cos(.pi * seconds * 1000 / crossingMs)) / 2
    }
}
