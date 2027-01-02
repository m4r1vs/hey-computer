import Foundation
import Observation

/// What happens while somebody speaks, in the words of the live feed that the Linux dictation program
/// writes. So the overlay reads the same on both systems.
public struct HoldEvent: Equatable, Sendable {
    public enum What: Equatable, Sendable {
        /// The key is down.
        case down
        /// The microphone really runs.
        case open
        /// `final` will not change any more, `live` may.
        case words(final: String, live: String)
        /// The key is up.
        case up(HoldVerdict)
        /// After speech. Empty if nothing was understood.
        case text(String)
        case cancelled
        case failed(HoldFailure)
    }

    /// Counts up with every hold.
    public let id: Int
    public let what: What

    public init(id: Int, what: What) {
        self.id = id
        self.what = what
    }
}

public enum HoldVerdict: String, Sendable {
    case tap, speech

    /// A hold that was shorter than this is a tap, whatever was heard.
    public static let shortest: Duration = .milliseconds(300)
}

public enum HoldFailure: String, Sendable {
    case microphone, transcription
}

/// The newest hold, for whatever shows it.
@MainActor
@Observable
public final class HoldState {
    public enum Phase: Equatable, Sendable {
        case idle
        /// The key is down, and the microphone does not run yet.
        case down
        case open
        /// Too short, or nothing was heard.
        case tap
        /// Words were heard, and the last of them are being worked out.
        case speech
        case text(String)
        case cancelled
        case failed(HoldFailure)
    }

    public private(set) var id = 0
    public private(set) var phase = Phase.idle
    public private(set) var final = ""
    public private(set) var live = ""

    public init() {}

    public var isHeld: Bool { phase == .down || phase == .open }
    /// Of both parts, as they are read.
    public var words: String { Self.join(final, live) }

    public func take(_ event: HoldEvent) {
        // The text of a hold can come when the next one has begun.
        guard event.id >= id else { return }
        if event.id > id {
            id = event.id
            (phase, final, live) = (.idle, "", "")
        }
        switch event.what {
        case .down: phase = .down
        case .open: phase = .open
        case .words(let final, let live): (self.final, self.live) = (final, live)
        case .up(let verdict): phase = verdict == .tap ? .tap : .speech
        case .text(let text): phase = .text(text)
        case .cancelled: phase = .cancelled
        case .failed(let reason): phase = .failed(reason)
        }
    }

    nonisolated public static func join(_ parts: String...) -> String {
        parts.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.joined(separator: " ")
    }
}
