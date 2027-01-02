import Foundation

/// Where a spoken request goes.
public enum Destination: Equatable, Sendable {
    /// It answers the question of this conversation. `inWindow` says on which page it is.
    case answer(conversation: UInt64, inWindow: Bool)
    /// On with the conversation that is shown there.
    case conversation(turn: UInt64, inWindow: Bool)
    case new

    /// What one of the two places for conversations shows: the window, or the prompt over other apps.
    public struct Place: Equatable, Sendable {
        /// Of a question that is open and on the screen.
        public var question: UInt64?
        /// Of a conversation that is open.
        public var turn: UInt64?
        public var hasFocus: Bool

        public init(question: UInt64? = nil, turn: UInt64? = nil, hasFocus: Bool = false) {
            (self.question, self.turn, self.hasFocus) = (question, turn, hasFocus)
        }
    }

    /// Of what is said in the prompt itself, and not with the key that works everywhere.
    public init(from prompt: Place?) {
        if let question = prompt?.question {
            self = .answer(conversation: question, inWindow: false)
        } else if let turn = prompt?.turn {
            self = .conversation(turn: turn, inWindow: false)
        } else {
            self = .new
        }
    }

    public var isInWindow: Bool {
        switch self {
        case .answer(_, let inWindow), .conversation(_, let inWindow): inWindow
        case .new: false
        }
    }

    /// The prompt is above the window. Nil is what is not on the screen.
    public init(prompt: Place?, window: Place?) {
        if let window, window.hasFocus, let question = window.question {
            self = .answer(conversation: question, inWindow: true)
        } else if let question = prompt?.question {
            self = .answer(conversation: question, inWindow: false)
        } else if let question = window?.question {
            self = .answer(conversation: question, inWindow: true)
        } else if let window, window.hasFocus, let turn = window.turn {
            self = .conversation(turn: turn, inWindow: true)
        } else {
            self = .new
        }
    }
}
