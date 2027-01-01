import Foundation

/// A line in the list of conversations: one that runs, waits or asks, or one that has ended.
public enum ConversationRow: Equatable, Identifiable, Sendable {
    case active(ViewerActiveThread)
    case ended(HistoryEntry)

    public enum State: Equatable, Sendable { case question, running, queued, unseen, failed, plain }

    /// Of its conversation, so that it stays the same line when its turn ends.
    public var id: UInt64 {
        switch self {
        case .active(let thread): thread.conversationId
        case .ended(let entry): entry.conversationId > 0 ? entry.conversationId : entry.turnId
        }
    }

    public var turnId: UInt64 {
        switch self {
        case .active(let thread): thread.turnId
        case .ended(let entry): entry.turnId
        }
    }

    public var title: String {
        let texts = switch self {
        case .active(let thread): [thread.title, thread.request]
        case .ended(let entry): [entry.title, entry.request, entry.prompt]
        }
        return texts.lazy.map(Self.line).first { !$0.isEmpty } ?? "#\(turnId)"
    }

    public var state: State {
        switch self {
        case .active(let thread):
            if thread.pendingQuestion != nil || thread.status == "needs_attention" { return .question }
            return thread.status == "queued" ? .queued : .running
        case .ended(let entry):
            if entry.status == "failed" { return .failed }
            return entry.unseen ? .unseen : .plain
        }
    }

    public var question: PendingQuestion? {
        if case .active(let thread) = self { thread.pendingQuestion } else { nil }
    }

    /// Whether an answer of it waits that nobody has opened. One that failed can be both.
    public var isUnseen: Bool {
        if case .ended(let entry) = self { entry.unseen } else { false }
    }

    /// What is below the title: what it does now, or how its answer begins.
    public func detail(_ copy: SharedCopy) -> String {
        switch self {
        case .active(let thread):
            switch state {
            case .question: return copy.turn.needsInput
            case .queued: return copy.list.queued
            default:
                let step = Self.line(thread.latestStatus ?? "")
                return step.isEmpty ? copy.list.running : step
            }
        case .ended(let entry):
            if entry.status == "failed" { return copy.turn.failed }
            let answer = Self.line(entry.answerSnippet.isEmpty ? entry.snippet : entry.answerSnippet)
            return answer.isEmpty && entry.status == "cancelled" ? copy.turn.cancelled : answer
        }
    }

    /// How long it has been running, `since` seconds after the list came, or how long ago it ended.
    public func time(_ copy: SharedCopy, since: TimeInterval, now: Date) -> String {
        switch self {
        case .active(let thread):
            return copy.time.elapsed(Int(thread.elapsedSecs) + Int(max(0, since)))
        case .ended(let entry):
            guard entry.createdAtMs > 0 else { return entry.createdAt }
            return copy.time.ago(
                atMs: entry.createdAtMs, nowMs: Int64(now.timeIntervalSince1970 * 1_000), date: entry.createdDate, today: now.localDate
            )
        }
    }

    private static func line(_ text: String) -> String {
        text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }
}

/// Lines of the list under one heading, or under none at its top.
public struct ConversationSection: Equatable, Identifiable, Sendable {
    public var title: String?
    public var rows: [ConversationRow]

    public var id: String { title ?? "" }

    public init(title: String?, rows: [ConversationRow]) {
        self.title = title
        self.rows = rows
    }

    /// Those that ask, run and wait, as the daemon has them, then what nobody has seen, then the days.
    /// What was looked for stays in the order of the search, and can be active and on the list at once.
    public static func sections(of feed: ViewerHistoryFeed, _ copy: SharedCopy, now: Date, isSearch: Bool) -> [ConversationSection] {
        let active = feed.activeThreads.map(ConversationRow.active), ended = feed.items.map(ConversationRow.ended)
        if isSearch {
            var known = Set<UInt64>()
            let rows = (active + ended).filter { known.insert($0.id).inserted }
            return rows.isEmpty ? [] : [.init(title: nil, rows: rows)]
        }
        var sections: [ConversationSection] = []
        if !active.isEmpty { sections.append(.init(title: nil, rows: active)) }
        let unseen = ended.filter(\.isUnseen)
        if !unseen.isEmpty { sections.append(.init(title: copy.list.unseen, rows: unseen)) }
        let today = now.localDate
        for row in ended where !row.isUnseen {
            guard case .ended(let entry) = row else { continue }
            let day = copy.time.day(entry.createdDate, today: today)
            if let index = sections.firstIndex(where: { $0.title == day }) {
                sections[index].rows.append(row)
            } else {
                sections.append(.init(title: day, rows: [row]))
            }
        }
        return sections
    }
}

public extension Date {
    /// Where the reader is, as the daemon writes a date: `2026-12-29`.
    var localDate: String {
        let parts = Calendar(identifier: .gregorian).dateComponents([.year, .month, .day], from: self)
        return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
    }
}

public extension PendingQuestion {
    var isYesOrNo: Bool { options.isEmpty && kind.lowercased() == "yes_no" }

    /// What can be answered with one press.
    func choices(_ copy: SharedCopy) -> [String] {
        isYesOrNo ? [copy.turn.yes, copy.turn.no] : options
    }
}
