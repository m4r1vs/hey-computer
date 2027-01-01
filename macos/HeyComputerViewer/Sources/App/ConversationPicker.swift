import AppKit
import Observation
import ViewerShared

/// What is looked for in the list of conversations, and which of them is chosen. The switcher and the page of all
/// conversations have one each.
@MainActor
@Observable
public final class ConversationPicker {
    @ObservationIgnored private unowned let appState: AppState
    /// How many there are at most while nothing is looked for. Nil for all.
    private let limit: Int?
    /// Whether Return has a conversation to open before a key was used. That row is marked.
    private let startsAtFirst: Bool
    /// Of the turn of a conversation.
    @ObservationIgnored private let onOpen: (UInt64) -> Void

    var query = "" {
        didSet { if query != oldValue { search() } }
    }
    /// What the daemon found for the query, or for the one before while it looks.
    private var found: ViewerHistoryFeed?
    private(set) var isSearching = false
    @ObservationIgnored private var searching: Task<Void, Never>?

    /// The conversation that the keys are at.
    private(set) var selection: UInt64?
    /// The answer that the keys are at, on the card of a question.
    private(set) var choice: Int?
    /// Who chose it.
    enum Mover { case keys, pointer, list }
    private(set) var mover = Mover.list
    /// Counts up when the field is to have the keyboard.
    private(set) var focusTrigger = 0
    /// What went wrong with the answer to the question of a conversation.
    private(set) var problems: [UInt64: String] = [:]

    init(appState: AppState, limit: Int? = nil, startsAtFirst: Bool = true, onOpen: @escaping (UInt64) -> Void) {
        self.appState = appState
        self.limit = limit
        self.startsAtFirst = startsAtFirst
        self.onOpen = onOpen
    }

    var words: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }

    var sections: [ConversationSection] {
        let feed = words.isEmpty ? appState.historyFeed : found ?? ViewerHistoryFeed()
        let all = ConversationSection.sections(of: feed, appState.copy, now: .now, isSearch: !words.isEmpty)
        guard let limit, words.isEmpty else { return all }
        var left = limit
        return all.compactMap { section in
            let rows = Array(section.rows.prefix(left))
            left -= rows.count
            return rows.isEmpty ? nil : ConversationSection(title: section.title, rows: rows)
        }
    }

    var rows: [ConversationRow] { sections.flatMap(\.rows) }
    var selected: ConversationRow? { rows.first { $0.id == selection } }

    /// As it is when it opens.
    func reset() {
        query = ""
        problems = [:]
        begin()
    }

    func focus() { focusTrigger += 1 }

    /// On the page nothing is chosen until the reader looks for something: a marked row would look like one that
    /// is special.
    private func begin() {
        if startsAtFirst || !words.isEmpty { selectFirst() } else { select(nil, by: .list) }
    }

    /// What is asked is answered on purpose, so the keys begin below it.
    func selectFirst() {
        let rows = rows
        select((rows.first { $0.question == nil } ?? rows.first)?.id, by: .list)
    }

    func select(_ id: UInt64?, by mover: Mover) {
        self.mover = mover
        guard id != selection else { return }
        selection = id
        choice = nil
    }

    /// The pointer came to a row, or went away from it.
    func point(at id: UInt64, _ isThere: Bool) {
        if isThere { select(id, by: .pointer) } else if !startsAtFirst, mover == .pointer, selection == id { begin() }
    }

    func move(by step: Int) {
        let rows = rows
        guard !rows.isEmpty else { return }
        let index = rows.firstIndex { $0.id == selection }
        let next = index.map { min(max($0 + step, 0), rows.count - 1) } ?? (step > 0 ? 0 : rows.count - 1)
        select(rows[next].id, by: .keys)
    }

    /// To the answer at the left or right, on a card that has some. Else the key is for something else.
    func choose(by step: Int) -> Bool {
        guard words.isEmpty, let question = selected?.question else { return false }
        let count = question.choices(appState.copy).count
        guard count > 0 else { return false }
        choice = choice.map { min(max($0 + step, 0), count - 1) } ?? (step > 0 ? 1 : 0)
        return true
    }

    /// Return: the answer that was chosen, or the conversation.
    func activate() {
        guard let row = selected else { return }
        if let choice, let question = row.question {
            let choices = question.choices(appState.copy)
            if choices.indices.contains(choice) { return answer(choices[choice], of: row) }
        }
        open(row)
    }

    /// What a key does to the list while the field has the focus. Nil if that is nothing.
    /// Escape clears the field first, and is for the owner of the list after that.
    enum Press { case done, escape }

    func press(_ event: NSEvent) -> Press? {
        let flags = event.modifierFlags.intersection([.command, .control, .option, .shift])
        if flags == .control {
            switch event.charactersIgnoringModifiers?.lowercased() {
            case "n", "j": move(by: 1)
            case "p": move(by: -1)
            default: return nil
            }
            return .done
        }
        guard flags.isEmpty else { return nil }
        switch event.keyCode {
        case 125: move(by: 1)
        case 126: move(by: -1)
        case 123: return choose(by: -1) ? .done : nil
        case 124: return choose(by: 1) ? .done : nil
        case 36, 76: activate()
        case 53:
            guard query.isEmpty else {
                query = ""
                return .done
            }
            return .escape
        default: return nil
        }
        return .done
    }

    func open(_ row: ConversationRow) {
        onOpen(row.turnId)
    }

    func answer(_ text: String, of row: ConversationRow) {
        choice = nil
        problems[row.id] = nil
        Task { [appState] in
            do {
                try await appState.sendAnswer(conversationId: row.id, answer: text)
            } catch {
                problems[row.id] = "\(appState.copy.composer.answerNotSent): \(error.localizedDescription)"
            }
            await appState.loadHistory()
        }
    }

    /// Once the reader has stopped typing.
    private func search() {
        searching?.cancel()
        let words = words
        guard !words.isEmpty else {
            found = nil
            isSearching = false
            begin()
            return
        }
        isSearching = true
        searching = Task { [weak appState] in
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled, let appState else { return }
            let feed = try? await appState.conversations(with: words)
            guard !Task.isCancelled else { return }
            found = feed
            isSearching = false
            selectFirst()
        }
    }
}
