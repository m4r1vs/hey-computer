import Foundation

/// The words of every app, from `assets/copy.json`, which is compiled in (`Package.swift`).
public struct SharedCopy: Decodable, Equatable, Sendable {
    public struct Brand: Decodable, Equatable, Sendable {
        public let app: String
        public let ai: String
    }

    public struct Sections: Decodable, Equatable, Sendable {
        public let conversations: String
    }

    public struct Ask: Decodable, Equatable, Sendable {
        public let action: String
        public let placeholder: String
        public let queuePlaceholder: String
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
        public let yes: String
        public let no: String
        public let answerHint: String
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
        public let unseen: String
        public let needsInput: String
        public let needInput: String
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
        public let writingDown: String
        public let nothingHeard: String
        public let queue: String
        public let waiting: String
        public let nudge: String
        public let nudgeNow: String
        public let nudgeHint: String
        public let remove: String
        public let attach: String
        public let removeAttachment: String
        public let notAttached: String
        public let notSent: String
        public let notReached: String
        public let wordsKept: String
        public let notQueued: String
        public let notNudged: String
        public let notRemoved: String
        public let notStopped: String
        public let answerNotSent: String
    }

    /// What is missing for speaking to Computer.
    public struct Voice: Decodable, Equatable, Sendable {
        public let keyTitle: String
        public let key: String
        public let microphoneTitle: String
        public let microphone: String
        public let openSettings: String
        public let notNow: String
        public let failed: String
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
        public let tryAgain: String
        public let answer: String
        public let open: String
        public let openInApp: String
        public let more: String
        public let back: String
        public let close: String
        public let cancel: String
        public let done: String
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

    public struct Empty: Decodable, Equatable, Sendable {
        public let conversations: String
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
        /// Below the title of a card that this app has nothing to draw of.
        public let unavailable: String
    }

    public let brand: Brand
    public let sections: Sections
    public let ask: Ask
    public let list: List
    public let thinking: Thinking
    public let turn: Turn
    public let composer: Composer
    public let voice: Voice
    public let action: Action
    public let time: Time
    public let fail: Fail
    public let empty: Empty
    public let exportSheet: ExportSheet
    public let shortcuts: Shortcuts
    public let card: Card

    public var defaultThinkingLabels: [String: String] {
        [
            "carbon": thinking.carbon,
            "deep": thinking.deep,
        ]
    }

    /// Without the words the build fails, so they can always be read.
    public static let shared = try! JSONDecoder().decode(SharedCopy.self, from: Data(PackageResources.copy_json))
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
