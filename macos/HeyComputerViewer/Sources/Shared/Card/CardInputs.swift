import Foundation
import Observation

/// One card, wherever it is shown.
public struct CardKey: Hashable, Sendable {
    public enum Turn: Hashable, Sendable {
        case id(UInt64)
        /// While it is being asked, a turn may have no id yet.
        case local(String)
    }

    public var turn: Turn
    public var card: String

    public init(turn: Turn, card: String) {
        self.turn = turn
        self.card = card
    }
}

/// What the reader has done to the cards: ticks, levels, typed text, unfolded
/// parts, and what of it a message has told. It lives outside of the views, which
/// come and go while the conversation scrolls. It can be typed text, so it is not
/// written to a file and not logged.
@MainActor
@Observable
public final class CardInputs {
    private struct Current: Equatable {
        var key: CardKey
        var widget: WidgetSpec
        var card: Card
    }

    @ObservationIgnored private var cards: [CardKey: CardInput] = [:]
    /// Those of the conversation on screen that no newer one has replaced, the newest first.
    private var current: [Current] = []

    /// Whether an answer is on its way in the conversation on screen. The card that
    /// asked for it is locked until it is there.
    @ObservationIgnored public var isAnswering = false {
        didSet { for input in cards.values { input.isAnswering = isAnswering } }
    }

    public init() {}

    /// The same object for as long as the card is there, so that a change to one
    /// card draws no other.
    public func input(of key: CardKey) -> CardInput {
        if let input = cards[key] { return input }
        let input = CardInput()
        input.isAnswering = isAnswering
        cards[key] = input
        return input
    }

    /// The turn has got its id.
    public func move(from old: CardKey.Turn, to new: CardKey.Turn) {
        for (key, input) in cards where key.turn == old {
            cards[key] = nil
            cards[CardKey(turn: new, card: key.card)] = input
        }
    }

    /// For another server, whose turns have the same numbers.
    public func removeAll() {
        cards = [:]
        current = []
    }

    // MARK: Changes that go along with a message

    /// For every change of the conversation on screen: its cards that no newer one has
    /// replaced, the newest first. Not all of them have a view.
    public func show(_ widgets: [(key: CardKey, widget: WidgetSpec)]) {
        let next = widgets.compactMap { key, widget -> Current? in
            // Reading a tree costs more than comparing it.
            if let same = current.first(where: { $0.key == key && $0.widget.view == widget.view && $0.widget.rev == widget.rev }) {
                return same
            }
            guard let card = widget.card else { return nil }
            input(of: key).cardChanged(to: card)
            return Current(key: key, widget: widget, card: card)
        }
        if next != current { current = next }
    }

    /// The changes that go along with `text`: those on the newest card that has some,
    /// without what the text says itself.
    private func waiting(beside text: String) -> (input: CardInput, changes: [CardChange])? {
        for shown in current {
            let input = input(of: shown.key)
            let changes = input.untold(in: shown.card).filter { !$0.stands(in: text) }
            if !changes.isEmpty { return (input, changes) }
        }
        return nil
    }

    /// The same as the lines that say them.
    public func lines(beside text: String) -> [String] {
        waiting(beside: text)?.changes.map(\.line) ?? []
    }

    /// They go along with no message, unless they are changed again.
    public func leave(beside text: String) {
        guard let (input, changes) = waiting(beside: text) else { return }
        input.leave(changes)
    }

    /// `text` is sent now, with the lines that this returns below it. What both say has
    /// been told from here on, so that the next message does not say it again.
    public func tell(with text: String) -> (lines: [String], message: UUID) {
        let message = UUID()
        let along = waiting(beside: text)
        for shown in current {
            let input = input(of: shown.key)
            input.tell(input.untold(in: shown.card).filter { $0.stands(in: text) }, in: message)
        }
        along?.input.tell(along?.changes ?? [], in: message)
        return (along?.changes.map(\.line) ?? [], message)
    }

    /// The message was not sent, so it has told nothing.
    public func takeBack(_ message: UUID) {
        for input in cards.values { input.takeBack(message) }
    }
}

/// What an input holds that Computer does not know of.
struct CardChange {
    fileprivate var name: String
    fileprivate var edit: CardInput.Edit
    /// As the reader sees it, in the composer and in the message.
    var line: String

    /// Also with something written behind it.
    func stands(in text: String) -> Bool {
        text.split(whereSeparator: \.isNewline).contains {
            $0.trimmingCharacters(in: .whitespaces) == line || $0.hasPrefix(line + " ")
        }
    }
}

/// What the owner of a card is asked to do.
public struct CardRequest: Equatable, Sendable {
    /// The name of the control. `nil` for a row that is a link itself.
    public var control: String?
    public var action: CardAction
    /// Those of all inputs of the card, as the daemon wants them.
    public var values: [String: InputValue]
    /// Of the card that the reader has seen. A newer one may be there by now.
    public var rev: String?

    public init(control: String?, action: CardAction, values: [String: InputValue], rev: String? = nil) {
        self.control = control
        self.action = action
        self.values = values
        self.rev = rev
    }
}

public enum CardOutcome: Equatable, Sendable {
    case accepted
    /// Nothing has happened. The text is shown on the card.
    case refused(String)
}

public typealias CardPerform = @MainActor (CardRequest) async -> CardOutcome

/// Of one card. It holds only what differs from the card. When the daemon changes
/// what an input holds, or what its row says, that wins, but a card that arrives
/// again unchanged takes nothing back.
@MainActor
@Observable
public final class CardInput {
    fileprivate struct Edit {
        var value: InputValue
        /// What the card held then.
        var over: InputValue?
        /// What the input was about then.
        var about: [String]

        /// Whether the card still says the same there.
        func isAbout(_ control: CardNode, _ about: [String]) -> Bool {
            over == control.initialValue && self.about == about
        }
    }

    private struct Chosen: Equatable {
        /// All of it: a newer card can have another one in its place.
        var course: CardNode.Course
        var point: Int
    }

    private struct ChosenRow: Equatable {
        var index: Int
        /// The words of its day. In the place of a week can come another one.
        var name: [String?]
    }

    private var edits: [String: Edit] = [:]
    private var folds: [String: Bool] = [:]
    /// The point whose cover is on the card, if that is not the card's own.
    private var chosen: Chosen?
    /// The row of the cover's `hours` whose page is shown, if that is not the card's own.
    private var chosenRow: ChosenRow?
    /// What the daemon has taken last. A change that it refuses goes back to this.
    @ObservationIgnored private var taken: [String: Edit] = [:]
    /// What messages have said about an input. The last one counts, and one that does
    /// not arrive is taken out again.
    private var told: [String: [(message: UUID, edit: Edit)]] = [:]
    /// What the reader does not want to say, by the input.
    private var left: [String: InputValue] = [:]

    /// The controls whose action is on its way.
    public private(set) var running: Set<String> = []
    /// Those of them that all inputs of the card have gone along with. What is shown is
    /// what is being done, so nothing can be changed.
    private var carrying: Set<String> = []
    /// The same for as long as the turn runs that one of them has started.
    private var isInTurn = false
    /// See `CardInputs`.
    @ObservationIgnored var isAnswering = false {
        didSet { if !isAnswering, isInTurn { isInTurn = false } }
    }
    /// Why the last action did not happen.
    public private(set) var problem: String?

    public init() {}

    /// Whether `control` has to wait for an answer: for its own, for any if it starts
    /// a turn, and as an input for what it went along with.
    public func isLocked(_ control: CardNode) -> Bool {
        if control.name.map(running.contains) == true || (control.action?.sends == true && !running.isEmpty) { return true }
        if case .button = control { return false }
        return isInTurn || !carrying.isEmpty
    }

    /// An input that acts by itself says nothing about the others, unless it starts a turn.
    private static func carriesAll(_ control: CardNode, _ action: CardAction) -> Bool {
        switch action {
        case .submit: true
        case .host(_, let sends): if case .button = control { true } else { sends }
        case .prompt, .compose, .url, .unknown: false
        }
    }

    /// What `control` holds, as it is shown.
    public func value(of control: CardNode, in card: Card) -> InputValue? {
        let own = control.initialValue
        guard card.isActive, let name = control.name, let edit = edits[name], edit.over == own,
              control.accepts(edit.value)
        else { return own }
        return edit.value
    }

    /// What every input of `card` holds, as it is shown and as it is sent.
    public func values(in card: Card) -> [String: InputValue] {
        var values: [String: InputValue] = [:]
        card.walk { node in
            if let name = node.name, let value = value(of: node, in: card) { values[name] = value }
        }
        return values
    }

    /// Changes nothing if the daemon would refuse `value`, or if the card is done.
    public func set(_ value: InputValue, of control: CardNode, in card: Card) {
        guard card.isActive, !isLocked(control), control.accepts(value) else { return }
        if problem != nil { problem = nil }
        if let name = control.name, left[name] != nil, value != self.value(of: control, in: card) { left[name] = nil }
        put(value, of: control, in: card)
    }

    private func put(_ value: InputValue, of control: CardNode, in card: Card) {
        guard let name = control.name else { return }
        let over = control.initialValue
        guard value != over else {
            edits[name] = nil
            return
        }
        let about = card.inputs.first { $0.name == name }?.about ?? []
        edits[name] = Edit(value: value, over: over, about: about)
    }

    /// Runs the action of `control`, unless it is locked.
    public func run(
        _ control: CardNode, in card: Card, copy: SharedCopy.Card, perform: @escaping CardPerform
    ) {
        guard let name = control.name, var action = control.action, !isLocked(control) else { return }
        if case .compose(let text, let hint) = action {
            action = .compose(copy.message(text, changes: changes(in: card)), hint: hint)
        }
        let request = CardRequest(control: name, action: action, values: values(in: card), rev: card.rev)
        let carriesAll = Self.carriesAll(control, action)
        // The turn that it starts knows them.
        let changes = carriesAll && action.sends ? untold(in: card) : []
        running.insert(name)
        if carriesAll { carrying.insert(name) }
        problem = nil
        Task {
            let outcome = await perform(request)
            running.remove(name)
            carrying.remove(name)
            if carriesAll, action.sends, isAnswering, outcome == .accepted { isInTurn = true }
            if outcome == .accepted { tell(changes, in: UUID()) }
            switch (outcome, control) {
            case (.accepted, .field):
                // The line has been sent. The next one starts empty.
                put(.text(""), of: control, in: card)
            case (.accepted, _):
                taken[name] = edits[name]
            case (.refused(let why), .field):
                problem = why
            case (.refused(let why), _):
                problem = why
                edits[name] = taken[name]
            }
        }
    }

    /// For every new copy of the card. What the daemon has overruled is forgotten
    /// here, or it would come back when an input happens to hold its old value again.
    public func cardChanged(to card: Card, from old: Card? = nil) {
        // It was about the card before. The first one of a new view is the same card.
        if old != nil, problem != nil { problem = nil }
        guard !edits.isEmpty || !taken.isEmpty || !told.isEmpty else { return }
        var inputs: [String: (control: CardNode, about: [String])] = [:]
        for input in card.inputs { inputs[input.name] = (input.control, input.about) }
        func isKept(_ name: String, _ edit: Edit) -> Bool {
            guard card.isActive, let (control, about) = inputs[name] else { return false }
            return edit.isAbout(control, about) && control.accepts(edit.value)
        }
        taken = taken.filter(isKept)
        let kept = edits.filter(isKept)
        if kept.count != edits.count { edits = kept }
        let known = told.filter { name, all in
            inputs[name].map { input in all.last?.edit.isAbout(input.control, input.about) == true } ?? false
        }
        if known.count != told.count { told = known }
    }

    /// `fold` is the name that `CardPlan` gives it.
    public func isOpen(_ fold: String, atFirst: Bool) -> Bool { folds[fold] ?? atFirst }

    public func setOpen(_ fold: String, _ isOpen: Bool) { folds[fold] = isOpen }

    /// The one that is marked. Of all courses of a card only one has it.
    public func marked(in course: CardNode.Course, of card: Card) -> Int? {
        guard let chosen = chosen(in: card) else { return course.current }
        return chosen.course == course ? chosen.point : nil
    }

    /// The point that is marked, or that the card's own cover is about, gives that one back. This is
    /// no change of the card, so nobody is told.
    public func choose(_ point: Int, in course: CardNode.Course, of card: Card) {
        let isBack = point == course.current || marked(in: course, of: card) == point
        guard card.cover != nil, isBack || course.points[point].cover != nil else { return }
        chosen = isBack ? nil : Chosen(course: course, point: point)
    }

    /// That of the card, or of the point that is chosen.
    public func cover(of card: Card) -> CardNode.Cover? {
        guard let own = card.cover else { return nil }
        return chosen(in: card).flatMap { $0.course.points[$0.point].cover } ?? own
    }

    private func chosen(in card: Card) -> Chosen? {
        guard let chosen else { return nil }
        var isThere = false
        card.walk { if case .course(let course) = $0, course == chosen.course { isThere = true } }
        return isThere ? chosen : nil
    }

    /// Which of the pages of `card` is shown.
    public func page(of card: Card) -> Int? {
        guard let pages = card.pages else { return nil }
        guard let chosenRow, pages.pages.indices.contains(chosenRow.index), Self.name(chosenRow.index, card) == chosenRow.name else {
            return pages.current
        }
        return chosenRow.index
    }

    /// Shows the page of a row. The row that is shown already gives the card's own one back. Nobody is
    /// told of this either.
    public func choose(row: Int, of card: Card) {
        guard let pages = card.pages, pages.pages.indices.contains(row), let name = Self.name(row, card) else { return }
        chosenRow = row == pages.current || row == page(of: card) ? nil : ChosenRow(index: row, name: name)
    }

    /// To the card's own page. False if that is the one that is shown.
    @discardableResult
    public func showOwnPage(of card: Card) -> Bool {
        guard page(of: card) != card.pages?.current else { return false }
        chosenRow = nil
        return true
    }

    private static func name(_ row: Int, _ card: Card) -> [String?]? {
        guard let rows = card.cover?.hours?.rows, rows.indices.contains(row) else { return nil }
        return [rows[row].label, rows[row].note]
    }

    // MARK: What a message says

    /// A line for each input that differs from the card. It goes into the composer,
    /// where the reader sees it and can change it.
    private func changes(in card: Card) -> [String] {
        card.inputs.compactMap { control, _, _ in
            guard control.action == nil, let value = value(of: control, in: card), value != control.initialValue else { return nil }
            return Self.line(control, value)
        }
    }

    /// The changes that no message has told. An input that was changed, told and changed
    /// back is one of them. One with an action has done its change itself, or sends it.
    fileprivate func untold(in card: Card) -> [CardChange] {
        guard card.isActive, !edits.isEmpty || !told.isEmpty else { return [] }
        return card.inputs.compactMap { control, name, about in
            guard control.action == nil, let value = value(of: control, in: card), value != left[name] else { return nil }
            let last = told[name]?.last?.edit
            let known = last?.isAbout(control, about) == true ? last?.value : control.initialValue
            guard value != known else { return nil }
            return CardChange(
                name: name, edit: Edit(value: value, over: control.initialValue, about: about), line: Self.line(control, value)
            )
        }
    }

    fileprivate func tell(_ changes: [CardChange], in message: UUID) {
        for change in changes { told[change.name, default: []].append((message, change.edit)) }
    }

    fileprivate func takeBack(_ message: UUID) {
        for (name, all) in told where all.contains(where: { $0.message == message }) {
            let others = all.filter { $0.message != message }
            told[name] = others.isEmpty ? nil : others
        }
    }

    fileprivate func leave(_ changes: [CardChange]) {
        for change in changes { left[change.name] = change.edit.value }
    }

    /// One line, or it could not be found again in what the reader has written.
    private static func line(_ control: CardNode, _ value: InputValue) -> String {
        let text = switch (control, value) {
        case (.item(let item), .tick(let isOn)): "\(isOn ? "✓" : "✗") \(item.title)"
        case (.toggle(let toggle), .tick(let isOn)): "\(isOn ? "✓" : "✗") \(toggle.label)"
        case (.slider(let slider), .level(let level)): "\(slider.label): \(slider.text(level))"
        case (.stepper(let stepper), .level(let level)): "\(stepper.label): \(stepper.text(level))"
        case (.choice(let choice), .text(let text)):
            "\(choice.label): \(choice.options.first { .text($0.value) == value }?.label ?? text)"
        case (.field(let field), .text(let text)): "\(field.label): \(text)"
        // No input holds anything else.
        default: ""
        }
        return text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }
}
