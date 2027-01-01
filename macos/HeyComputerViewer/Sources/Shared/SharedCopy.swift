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
        public let takenIn: String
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

    /// The list of conversations: questions, running, queued, finished and not seen, then by day (`Time.day`).
    public struct List: Decodable, Equatable, Sendable {
        public let all: String
        public let search: String
        public let clearSearch: String
        public let searching: String
        public let loading: String
        public let noMatches: String
        public let noMatchesHint: String
        public let running: String
        public let queued: String
        public let moreQueued: String
        public let unseen: String
        public let needsInput: String
        public let needInput: String
        public let spoken: String
        public let oneTurn: String
        public let turns: String
        public let open: String
        public let notLoaded: String
        public let onlyThisDevice: String
    }

    /// The one button of the composer, and a message that waits for the running turn.
    public struct Composer: Decodable, Equatable, Sendable {
        public let send: String
        public let stop: String
        public let dictate: String
        public let stopDictating: String
        public let listening: String
        public let nothingHeard: String
        public let queue: String
        public let waiting: String
        public let nudge: String
        public let nudgeNow: String
        public let nudgeHint: String
        public let remove: String
        public let edit: String
        public let attach: String
        public let removeAttachment: String
        public let notAttached: String
        public let notSent: String
        public let notQueued: String
        public let notNudged: String
        public let notRemoved: String
        public let notStopped: String
        public let answerNotSent: String
    }

    /// What a button, a menu or a key does, by the same word everywhere.
    public struct Action: Decodable, Equatable, Sendable {
        public let copy: String
        public let copied: String
        public let copyCode: String
        public let nothingToCopy: String
        public let readAloud: String
        public let stopReading: String
        public let nothingToRead: String
        public let info: String
        public let export: String
        public let nothingToExport: String
        public let refresh: String
        public let reply: String
        public let answer: String
        public let open: String
        public let openInApp: String
        public let more: String
        public let less: String
        public let expanded: String
        public let collapsed: String
        public let back: String
        public let close: String
        public let cancel: String
        public let done: String
        public let save: String
        public let find: String
        public let shortcuts: String
        public let notOpened: String
    }

    /// Days and times of day. `tests/fixtures/copy-times.json` has the cases that all hosts follow.
    public struct Time: Decodable, Equatable, Sendable {
        public let today: String
        public let yesterday: String
        public let day: String
        public let dayOfYear: String
        public let justNow: String
        public let minutesAgo: String
        public let hoursAgo: String
        public let daysAgo: String
        public let seconds: String
        public let minutes: String
        public let hours: String
        public let weekdays: [String]
        public let months: [String]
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

    /// What the desktop apps say where an answer is written to a file.
    public struct ExportSheet: Decodable, Equatable, Sendable {
        public let hint: String
        public let thisAnswer: String
        public let wholeConversation: String
        public let markdown: String
        public let webPage: String
        public let plainText: String
    }

    /// The list of keys of the desktop apps. The keys differ, what they do has the same words.
    public struct Shortcuts: Decodable, Equatable, Sendable {
        public let hint: String
        public let scrolling: String
        public let thisConversation: String
        public let composer: String
        public let scroll: String
        public let halfPage: String
        public let lineUp: String
        public let ends: String
        public let history: String
        public let goTo: String
        public let choose: String
        public let chooseAnswer: String
        public let find: String
        public let nextMatch: String
        public let copy: String
        public let copyNumber: String
        public let saveToVault: String
        public let export: String
        public let readAloud: String
        public let info: String
        public let dropCaps: String
        public let closeWindow: String
        public let write: String
        public let answer: String
        public let send: String
        public let newLine: String
        public let nudge: String
        public let editor: String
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
    public let list: List
    public let schedules: Schedules
    public let thinking: Thinking
    public let turn: Turn
    public let composer: Composer
    public let action: Action
    public let time: Time
    public let fail: Fail
    public let status: Status
    public let empty: Empty
    public let coding: Coding
    public let exportSheet: ExportSheet
    public let shortcuts: Shortcuts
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
            activeConversations: "Active",
            projects: "Projects",
            schedules: "Schedules",
            memory: "Memory",
            coding: "Coding",
            codingSessions: "Coding Sessions"
        ),
        list: List(
            all: "All conversations",
            search: "Search conversations…",
            clearSearch: "Clear search",
            searching: "Searching…",
            loading: "Loading conversations…",
            noMatches: "No matching conversations",
            noMatchesHint: "Try a different search term.",
            running: "Running",
            queued: "Queued",
            moreQueued: "{n} more queued",
            unseen: "Not seen yet",
            needsInput: "1 needs your input",
            needInput: "{n} need your input",
            spoken: "Spoken",
            oneTurn: "1 turn",
            turns: "{n} turns",
            open: "Open conversation",
            notLoaded: "Could not load the conversations",
            onlyThisDevice: "No connection, so only this device was searched"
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
            takenIn: "Added to the running answer",
            retrying: "Retrying with deep profile…",
            waitingForInput: "Needs your input",
            waitingForCoding: "Waiting for coding session…",
            oneStep: "1 step",
            steps: "{n} steps",
            showSteps: "Show steps",
            hideSteps: "Hide steps",
            needsInput: "Needs your input",
            needsInputShort: "Input?",
            question: "Needs your input",
            yes: "Yes",
            no: "No",
            answerHint: "Type your answer…",
            otherAnswerHint: "Or type another answer…",
            sendAnswer: "Send answer",
            copyAnswer: "Copy answer",
            cancelled: "Stopped",
            failed: "Could not answer",
            failedDetail: "Computer could not complete this request.",
            refused: "Refused commands",
            noOutput: "(no output)"
        ),
        composer: Composer(
            send: "Send",
            stop: "Stop",
            dictate: "Dictate",
            stopDictating: "Stop dictating",
            listening: "Listening…",
            nothingHeard: "Nothing heard",
            queue: "Queue follow-up",
            waiting: "Queued follow-ups",
            nudge: "Nudge",
            nudgeNow: "Nudge now",
            nudgeHint: "Interrupt and redirect",
            remove: "Remove",
            edit: "Edit",
            attach: "Attach files or images",
            removeAttachment: "Remove attachment",
            notAttached: "Could not attach every file",
            notSent: "Your message was not sent. It is still in the composer.",
            notQueued: "Could not queue the follow-up",
            notNudged: "Could not nudge Computer",
            notRemoved: "Could not remove the follow-up",
            notStopped: "Could not stop it",
            answerNotSent: "Could not send the answer"
        ),
        action: Action(
            copy: "Copy",
            copied: "Copied",
            copyCode: "Copy code",
            nothingToCopy: "Nothing to copy yet",
            readAloud: "Read aloud",
            stopReading: "Stop reading",
            nothingToRead: "Nothing to read aloud yet",
            info: "Info",
            export: "Export",
            nothingToExport: "Nothing to export yet",
            refresh: "Refresh",
            reply: "Reply",
            answer: "Answer",
            open: "Open",
            openInApp: "Open in Hey Computer",
            more: "More",
            less: "Less",
            expanded: "Expanded",
            collapsed: "Collapsed",
            back: "Back",
            close: "Close",
            cancel: "Cancel",
            done: "Done",
            save: "Save",
            find: "Find in page…",
            shortcuts: "Keyboard shortcuts",
            notOpened: "Could not open the conversation"
        ),
        time: Time(
            today: "Today",
            yesterday: "Yesterday",
            day: "{weekday} {day} {month}",
            dayOfYear: "{weekday} {day} {month} {year}",
            justNow: "Just now",
            minutesAgo: "{n}m ago",
            hoursAgo: "{n}h ago",
            daysAgo: "{n}d ago",
            seconds: "{n}s",
            minutes: "{m}m {s}s",
            hours: "{h}h {m}m",
            weekdays: [
                "Mon",
                "Tue",
                "Wed",
                "Thu",
                "Fri",
                "Sat",
                "Sun",
            ],
            months: [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ]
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
            takeover: "Take over from Computer",
            handback: "Hand back to Computer"
        ),
        exportSheet: ExportSheet(
            hint: "Goes to the Downloads folder and replaces no file there.",
            thisAnswer: "This answer",
            wholeConversation: "Whole conversation",
            markdown: "Markdown",
            webPage: "Web page",
            plainText: "Plain text"
        ),
        shortcuts: Shortcuts(
            hint: "Single letters work while you do not write. Esc takes one layer after the other away and never stops an answer.",
            scrolling: "Scrolling",
            thisConversation: "This conversation",
            composer: "Composer",
            scroll: "Scroll down / up",
            halfPage: "Half a page down / up",
            lineUp: "One line up",
            ends: "Go to the start / end",
            history: "Go back / forward",
            goTo: "Go to another conversation",
            choose: "Choose a conversation and open it",
            chooseAnswer: "Choose an answer to a question",
            find: "Find in the conversation, or in the list",
            nextMatch: "Next / previous match",
            copy: "Copy the selection, or all of it",
            copyNumber: "Copy its number",
            saveToVault: "Save it to the Obsidian vault",
            export: "Export it",
            readAloud: "Read aloud, or stop reading",
            info: "Show when and how it was answered",
            dropCaps: "Large first letters on or off",
            closeWindow: "Close the window",
            write: "Write a message",
            answer: "Answer a question with its first / second choice",
            send: "Send, or queue a follow-up",
            newLine: "New line",
            nudge: "Nudge: interrupt and redirect",
            editor: "Write in your text editor"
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

public extension SharedCopy.List {
    /// How many conversations wait for the reader. Nothing for none.
    func waiting(_ count: Int) -> String {
        switch count {
        case ..<1: return ""
        case 1: return needsInput
        default: return needInput.replacingOccurrences(of: "{n}", with: "\(count)")
        }
    }

    /// Nothing for a conversation of one turn.
    func turns(_ count: Int) -> String {
        count <= 1 ? "" : turns.replacingOccurrences(of: "{n}", with: "\(count)")
    }
}

public extension SharedCopy.Time {
    /// The heading of a day: `Today`, `Yesterday`, `Tue 29 December`, and with the year if it is
    /// another one. Both dates are local, as `2026-12-29`. What is no date is given back.
    func day(_ date: String, today now: String) -> String {
        guard let then = Self.parsed(date), let current = Self.parsed(now) else { return date }
        switch current.number - then.number {
        case 0: return today
        case 1: return yesterday
        default: break
        }
        // 1970-01-01 was a Thursday.
        let weekday = weekdays[((then.number + 3) % 7 + 7) % 7]
        let form: String = then.year == current.year ? day : dayOfYear
        return form
            .replacingOccurrences(of: "{weekday}", with: weekday)
            .replacingOccurrences(of: "{day}", with: "\(then.day)")
            .replacingOccurrences(of: "{month}", with: months[then.month - 1])
            .replacingOccurrences(of: "{year}", with: "\(then.year)")
    }

    /// How long ago something was, and after a week its day. `date` is the local date of `atMs`.
    func ago(atMs: Int64, nowMs: Int64, date: String, today now: String) -> String {
        func fill(_ form: String, _ n: Int) -> String {
            form.replacingOccurrences(of: "{n}", with: "\(n)")
        }
        let minutes = Int(max(0, nowMs - atMs) / 60_000)
        switch minutes {
        case 0: return justNow
        case 1..<60: return fill(minutesAgo, minutes)
        case 60..<1440: return fill(hoursAgo, minutes / 60)
        default:
            if let then = Self.parsed(date), let current = Self.parsed(now),
                (2..<7).contains(current.number - then.number)
            {
                return fill(daysAgo, current.number - then.number)
            }
            return day(date, today: now)
        }
    }

    /// How long something has been running: `48s`, `1m 12s`, `2h 5m`.
    func elapsed(_ secs: Int) -> String {
        (secs < 60 ? seconds : secs < 3600 ? minutes : hours)
            .replacingOccurrences(of: "{h}", with: "\(secs / 3600)")
            .replacingOccurrences(of: "{m}", with: "\(secs / 60 % 60)")
            .replacingOccurrences(of: "{s}", with: "\(secs % 60)")
            .replacingOccurrences(of: "{n}", with: "\(secs)")
    }

    /// `number` counts the days since 1970-01-01.
    private static func parsed(_ date: String) -> (number: Int, year: Int, month: Int, day: Int)? {
        let parts = date.split(separator: "-", omittingEmptySubsequences: false).map { Int($0) }
        guard parts.count == 3, let year = parts[0], let month = parts[1], let day = parts[2],
            (1...12).contains(month), (1...31).contains(day), year > 0
        else { return nil }
        let shifted = month > 2 ? year : year - 1
        let era = shifted / 400
        let yearOfEra = shifted % 400
        let dayOfYear = (153 * ((month + 9) % 12) + 2) / 5 + day - 1
        let dayOfEra = yearOfEra * 365 + yearOfEra / 4 - yearOfEra / 100 + dayOfYear
        return (era * 146_097 + dayOfEra - 719_468, year, month, day)
    }
}

public extension SharedCopy {
    init(data: Data) throws {
        self = try JSONDecoder().decode(SharedCopy.self, from: data)
    }
}
