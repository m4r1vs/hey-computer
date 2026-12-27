import Foundation

/// A use of a control that the daemon acts on (`CardAction.submit` and `.host`), as
/// the bridge command `card_action` takes it. It only names the control: what that
/// does, the daemon takes from its own copy of the card.
public struct CardPress: Equatable, Sendable {
    public static let command = "card_action"

    public var turnID: UInt64
    public var widgetID: String
    /// Of the card that the reader has pressed on. The daemon refuses the press if the
    /// card has changed since.
    public var rev: String
    public var control: String
    public var values: [String: InputValue]
    /// The same press keeps it until the daemon has given a definite answer
    /// (`CardPresses`), so that nothing is done twice.
    public var actionID = UUID().uuidString.lowercased()

    /// `nil` for what the daemon has no part in, or cannot find.
    public init?(_ request: CardRequest, on widget: WidgetSpec, turn: UInt64) {
        switch request.action {
        case .submit, .host: break
        case .prompt, .compose, .url, .unknown: return nil
        }
        guard let control = request.control, let rev = request.rev else { return nil }
        turnID = turn
        widgetID = widget.id
        self.rev = rev
        self.control = control
        values = request.values
    }

    public var fields: [String: AnyCodable] {
        [
            "turnId": .uint(turnID), "widgetId": .string(widgetID), "rev": .string(rev), "control": .string(control),
            "values": .object(values.mapValues(\.raw)), "actionId": .string(actionID),
        ]
    }
}

/// The last press of each control whose end nobody knows.
public struct CardPresses {
    private struct Control: Hashable {
        var turn: UInt64
        var widget: String
        var name: String

        init(_ press: CardPress) { (turn, widget, name) = (press.turnID, press.widgetID, press.control) }
    }

    private var unsettled: [Control: CardPress] = [:]

    public init() {}

    /// To be asked before `press` is sent. On, off and on again are three presses, so
    /// only the last one can be meant again.
    public mutating func identify(_ press: inout CardPress) {
        if let last = unsettled[Control(press)] {
            var again = press
            again.actionID = last.actionID
            if again == last { press = last }
        }
        unsettled[Control(press)] = press
    }

    public mutating func settle(_ press: CardPress) {
        if unsettled[Control(press)] == press { unsettled[Control(press)] = nil }
    }
}

/// What became of a `CardPress`: the reply to the command, and also the event of the
/// same name, which comes when a turn that a control started has done its work.
public struct CardReply: Equatable, Sendable {
    public enum Outcome: String, Sendable {
        case done
        /// A turn is on its way. The reply has all that the reply to `ask` has.
        case started
        case refused, unavailable, failed
    }

    /// A card that takes the place of the one with the same id in that turn.
    public struct Replacement: Equatable, Sendable {
        public var turnID: UInt64
        public var widget: WidgetSpec
    }

    public var outcome: Outcome
    /// Whether the daemon is through with it. If not, it may still be doing it, or
    /// have done it.
    public var isSettled: Bool
    /// For the reader, or empty.
    public var message: String
    public var replacements: [Replacement]

    public init(_ data: AnyCodable?) {
        // What this app does not know has not visibly worked.
        outcome = data?["outcome"]?.stringValue.flatMap(Outcome.init) ?? .failed
        isSettled = data?["settled"]?.boolValue ?? (outcome != .failed)
        message = data?["message"]?.stringValue ?? ""
        replacements = (data?["widgets"]?.arrayValue ?? []).compactMap { raw in
            guard let turn = (raw["turn_id"] ?? raw["turnId"])?.uint64Value,
                  let widget = try? raw["widget"]?.decode(WidgetSpec.self) else { return nil }
            return Replacement(turnID: turn, widget: widget)
        }
    }

    /// For `CardPerform`.
    public func result(_ copy: SharedCopy.Card) -> CardOutcome {
        switch outcome {
        case .done, .started: .accepted
        case .refused, .unavailable, .failed: .refused(message.isEmpty ? copy.bad : message)
        }
    }
}
