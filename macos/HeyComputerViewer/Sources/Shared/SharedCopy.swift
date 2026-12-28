import Foundation

/// Canonical shared copy from `assets/copy.json`, shared across macOS, Linux, and Android.
public struct SharedCopy: Decodable, Equatable, Sendable {
    public struct Brand: Decodable, Equatable, Sendable {
        public let app: String
        public let ai: String
        public let windowTitleWith: String
    }

    public struct Ask: Decodable, Equatable, Sendable {
        public let action: String
        public let placeholder: String
        public let queuePlaceholder: String
        public let emptySubtitle: String
    }

    public struct Sections: Decodable, Equatable, Sendable {
        public let conversations: String
        public let activeConversations: String
        public let projects: String
        public let schedules: String
        public let memory: String
        public let coding: String
        public let codingSessions: String
    }

    public struct Schedules: Decodable, Equatable, Sendable {
        public let pause: String
        public let paused: String
        public let resume: String
        public let resumed: String
        public let delete: String
        public let deleted: String
        public let managedPauseHint: String
    }

    public struct Thinking: Decodable, Equatable, Sendable {
        public let deep: String
        public let carbon: String
    }

    public struct Turn: Decodable, Equatable, Sendable {
        public let thinking: String
        public let streaming: String
        public let queued: String
        public let resuming: String
        public let retrying: String
        public let waitingForInput: String
        public let waitingForCoding: String
        public let oneStep: String
        public let steps: String
        public let showSteps: String
        public let hideSteps: String
        public let needsInput: String
        public let needsInputShort: String
        public let question: String
        public let yes: String
        public let no: String
        public let answerHint: String
        public let otherAnswerHint: String
        public let sendAnswer: String
        public let copyAnswer: String
        public let cancelled: String
        public let failed: String
        public let failedDetail: String
        public let refused: String
        public let noOutput: String
    }

    public struct Fail: Decodable, Equatable, Sendable {
        public let cancelled: String
        public let timeout: String
        public let limitReached: String
        public let agentDown: String
        public let keyringLocked: String
        public let agentError: String
        public let denied: String
        public let empty: String
        public let unconfigured: String
        public let networkError: String
        /// The connection broke off before anything said whether a message was taken.
        public let mayHaveArrived: String
        public let unknown: String
    }

    public struct Status: Decodable, Equatable, Sendable {
        public let connected: String
        public let connecting: String
        public let offline: String
        public let revoked: String
        public let error: String
    }

    public struct Empty: Decodable, Equatable, Sendable {
        public let conversations: String
        public let projects: String
        public let schedules: String
        public let codingSessions: String
    }

    public struct Coding: Decodable, Equatable, Sendable {
        public let takeover: String
        public let handback: String
    }

    /// What the app says on a card besides the card's own text.
    public struct Card: Decodable, Equatable, Sendable {
        public let done: String
        /// On a card whose group has a newer one.
        public let superseded: String
        public let good: String
        public let warn: String
        public let bad: String
        /// The button of a field.
        public let send: String
        /// Above what the reader has changed, when that goes into the composer or along with a message.
        public let changes: String
        /// At the composer, for what goes along with the next message.
        public let changesChipOne: String
        public let changesChipMany: String
        public let changesRemove: String
        public let cut: String
        /// Below the title of a card that this app has nothing to draw of.
        public let unavailable: String
    }

    public let brand: Brand
    public let ask: Ask
    public let sections: Sections
    public let schedules: Schedules
    public let thinking: Thinking
    public let turn: Turn
    public let fail: Fail
    public let status: Status
    public let empty: Empty
    public let coding: Coding
    public let card: Card

    public func windowTitle(_ subtitle: String) -> String {
        let trimmed = subtitle.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed == brand.app {
            return brand.app
        }
        return brand.windowTitleWith.replacingOccurrences(of: "{title}", with: trimmed)
    }

    public var defaultThinkingLabels: [String: String] {
        [
            "carbon": thinking.carbon,
            "deep": thinking.deep,
        ]
    }

    /// Safe fallback used only if `copy.json` cannot be loaded at runtime.
    /// `SharedCopyTests` enforces exact equality with `assets/copy.json`.
    public static let fallback = SharedCopy(
        brand: Brand(
            app: "Hey Computer",
            ai: "Computer",
            windowTitleWith: "Hey Computer — {title}"
        ),
        ask: Ask(
            action: "Ask Computer",
            placeholder: "Ask Computer…",
            queuePlaceholder: "Queue follow-up…",
            emptySubtitle: "Ask a question below to start a new conversation."
        ),
        sections: Sections(
            conversations: "Conversations",
            activeConversations: "Active Conversations",
            projects: "Projects",
            schedules: "Schedules",
            memory: "Memory",
            coding: "Coding",
            codingSessions: "Coding Sessions"
        ),
        schedules: Schedules(
            pause: "Pause",
            paused: "Paused",
            resume: "Resume",
            resumed: "Resumed",
            delete: "Delete",
            deleted: "Deleted",
            managedPauseHint: "Managed in config — pause instead of deleting"
        ),
        thinking: Thinking(
            deep: "Pondering hard…",
            carbon: "Diving deep into this rabbit hole…"
        ),
        turn: Turn(
            thinking: "Thinking…",
            streaming: "Streaming…",
            queued: "Queued…",
            resuming: "Resuming…",
            retrying: "Retrying with deep profile…",
            waitingForInput: "Waiting for your input",
            waitingForCoding: "Waiting for coding session…",
            oneStep: "1 step",
            steps: "{n} steps",
            showSteps: "Show steps",
            hideSteps: "Hide steps",
            needsInput: "Needs your input",
            needsInputShort: "Input?",
            question: "Question",
            yes: "Yes",
            no: "No",
            answerHint: "Type your answer…",
            otherAnswerHint: "Or type another answer…",
            sendAnswer: "Send answer",
            copyAnswer: "Copy answer",
            cancelled: "Cancelled",
            failed: "Could not answer",
            failedDetail: "Computer could not complete this request.",
            refused: "Refused commands",
            noOutput: "(no output)"
        ),
        fail: Fail(
            cancelled: "Request cancelled",
            timeout: "Request timed out",
            limitReached: "Limit reached",
            agentDown: "Computer is not running",
            keyringLocked: "Keyring is locked",
            agentError: "Computer refused the request",
            denied: "Command refused",
            empty: "No answer",
            unconfigured: "Automation is not set up",
            networkError: "Network error",
            mayHaveArrived: "Connection lost. Your message may have arrived.",
            unknown: "Request failed"
        ),
        status: Status(
            connected: "Connected",
            connecting: "Connecting…",
            offline: "Offline",
            revoked: "Revoked",
            error: "Error"
        ),
        empty: Empty(
            conversations: "No conversations yet",
            projects: "No projects found",
            schedules: "No schedules configured",
            codingSessions: "No coding sessions"
        ),
        coding: Coding(
            takeover: "Takeover from Computer",
            handback: "Handback to Computer"
        ),
        card: Card(
            done: "Done",
            superseded: "Replaced by a newer card",
            good: "Good",
            warn: "Warning",
            bad: "Problem",
            send: "Send",
            changes: "Changes on the card:",
            changesChipOne: "1 change on the card",
            changesChipMany: "{n} changes on the card",
            changesRemove: "Send without them",
            cut: "The rest of this card is too large to show.",
            unavailable: "This card cannot be shown here."
        )
    )
}

public extension SharedCopy.Card {
    /// `text` with what was changed on a card below it, if anything was.
    func message(_ text: String, changes lines: [String]) -> String {
        guard !lines.isEmpty else { return text }
        let below = ([changes] + lines).joined(separator: "\n")
        return text.isEmpty ? below : text + "\n\n" + below
    }

    func changesChip(_ count: Int) -> String {
        count == 1 ? changesChipOne : changesChipMany.replacingOccurrences(of: "{n}", with: "\(count)")
    }
}

public extension SharedCopy {
    init(data: Data) throws {
        self = try JSONDecoder().decode(SharedCopy.self, from: data)
    }
}
