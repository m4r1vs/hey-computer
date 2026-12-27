import Foundation

/// Where a card stands in its conversation.
public enum CardStanding: Sendable {
    case live
    /// What it was for has happened.
    case done
    /// The conversation has a newer card of the same group.
    case superseded

    /// What has happened stays so, whatever came after it.
    public init(isActive: Bool, isSuperseded: Bool) {
        self = !isActive ? .done : isSuperseded ? .superseded : .live
    }
}

/// What the place where a card is shown can do.
public struct CardAbilities: Equatable, Sendable {
    /// An answer is on its way in this conversation. Nothing that sends a message
    /// can be used until it is there.
    public var isAnswering = false
    /// The daemon finds a card by its turn.
    public var hasTurnID = true
    /// Whether the daemon can be asked to do something itself: it has sent a `rev` with
    /// the card.
    public var hasDaemonActions = false

    public init(isAnswering: Bool = false, hasTurnID: Bool = true, hasDaemonActions: Bool = false) {
        self.isAnswering = isAnswering
        self.hasTurnID = hasTurnID
        self.hasDaemonActions = hasDaemonActions
    }
}

public enum CardAccess: Sendable {
    case ready
    /// Shown, and cannot be used, or not yet.
    case disabled
    /// Not shown: there is nothing to do any more.
    case hidden

    /// The one place that decides whether a button of a card, or an input with an
    /// action, can be used.
    public init(_ action: CardAction?, _ standing: CardStanding, _ abilities: CardAbilities) {
        if case .url(let url) = action {
            self = CardLink(url) == nil ? .disabled : .ready
            return
        }
        guard standing != .superseded else {
            self = .hidden
            return
        }
        let isReady: Bool
        switch action {
        case nil:
            self = standing == .done ? .hidden : .disabled
            return
        case .unknown, .url: isReady = false
        case .prompt: isReady = !abilities.isAnswering
        case .compose: isReady = true
        case .submit: isReady = abilities.hasDaemonActions && abilities.hasTurnID && !abilities.isAnswering
        case .host(_, let sends):
            isReady = abilities.hasDaemonActions && abilities.hasTurnID && !(sends && abilities.isAnswering)
        }
        self = isReady ? .ready : .disabled
    }

    /// Whether the reader can change what `control` holds. One without an action
    /// only holds it.
    public static func canChange(_ control: CardNode, _ standing: CardStanding, _ abilities: CardAbilities) -> Bool {
        guard standing == .live else { return false }
        guard let action = control.action else { return true }
        if CardAccess(action, standing, abilities) == .ready { return true }
        // Typing sends nothing yet.
        guard case .field = control else { return false }
        return CardAccess(action, standing, CardAbilities(isAnswering: false, hasDaemonActions: abilities.hasDaemonActions)) == .ready
    }
}

/// An address that a card may open. The daemon lets only https through, and
/// this is the second look.
public struct CardLink: Equatable, Sendable {
    public let url: URL

    public init?(_ text: String) {
        guard let url = URL(string: text), url.scheme?.lowercased() == "https", url.host()?.isEmpty == false else {
            return nil
        }
        self.url = url
    }
}
