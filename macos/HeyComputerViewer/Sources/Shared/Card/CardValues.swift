import Foundation

/// What an input holds: a tick, a slider's position, or text (a field's, or the
/// value of the chosen option). The rules are those of `src/widget/values.rs`.
public enum InputValue: Sendable {
    case tick(Bool)
    case level(Int)
    case text(String)

    public init?(_ raw: AnyCodable) {
        if let flag = raw.boolValue {
            self = .tick(flag)
        } else if let number = raw.intValue {
            self = .level(number)
        } else if let text = raw.stringValue {
            self = .text(text)
        } else {
            return nil
        }
    }

    public var raw: AnyCodable {
        switch self {
        case .tick(let isOn): .bool(isOn)
        case .level(let level): .int(Int64(level))
        case .text(let text): .string(text)
        }
    }
}

extension InputValue: Equatable {
    /// Texts by their bytes, as the daemon compares them. To Swift, two ways to
    /// write an é are equal.
    public static func == (a: InputValue, b: InputValue) -> Bool {
        switch (a, b) {
        case (.tick(let a), .tick(let b)): a == b
        case (.level(let a), .level(let b)): a == b
        case (.text(let a), .text(let b)): a.utf8.elementsEqual(b.utf8)
        default: false
        }
    }
}

public extension CardNode {
    /// What the element holds as the card shows it, or `nil` if it is no input. A
    /// choice with nothing chosen is one, but holds nothing. What the card says is
    /// brought to what the control can show: a level into its range, and a choice
    /// that is none of the options to nothing.
    var initialValue: InputValue? {
        switch self {
        case .item(let item): item.name == nil ? nil : item.checked.map(InputValue.tick)
        case .toggle(let toggle): .tick(toggle.checked)
        case .slider(let slider): .level(slider.nearest(to: Double(slider.value)))
        case .stepper(let stepper): .level(Swift.max(stepper.min, Swift.min(stepper.value, stepper.max)))
        case .choice(let choice): choice.value.map(InputValue.text).flatMap { accepts($0) ? $0 : nil }
        case .field(let field): .text(field.value ?? "")
        default: nil
        }
    }

    /// Whether the daemon would take `value` for this input of an active card. It
    /// refuses what the card does not offer, so a value from before a change of the
    /// card has to be looked at again.
    func accepts(_ value: InputValue) -> Bool {
        switch (self, value) {
        case (.item(let item), .tick): item.name != nil && item.checked != nil
        case (.toggle, .tick): true
        case (.slider(let slider), .level(let level)):
            slider.min <= level && level <= slider.max && (slider.step == 0 || (level - slider.min) % slider.step == 0)
        case (.stepper(let stepper), .level(let level)): stepper.min <= level && level <= stepper.max
        case (.choice(let choice), .text): choice.options.contains { .text($0.value) == value }
        case (.field, .text(let text)): CardNode.Field.text(from: text).utf8.elementsEqual(text.utf8)
        default: false
        }
    }
}

public extension CardNode.Field {
    /// As the daemon counts them, not as Swift does.
    static let maxScalars = 2_000

    /// What of `typed` a field can hold: one line, and no more than the daemon takes.
    static func text(from typed: String) -> String {
        var text = String.UnicodeScalarView()
        for scalar in typed.unicodeScalars.prefix(maxScalars) {
            let breaks = scalar.properties.generalCategory == .control || scalar == "\u{2028}" || scalar == "\u{2029}"
            text.append(breaks ? " " : scalar)
        }
        return String(text)
    }
}

public extension CardNode.Slider {
    func text(_ level: Int) -> String {
        switch unit {
        case nil, "": "\(level)"
        case "%": "\(level)%"
        case let unit?: "\(level)\u{A0}\(unit)"
        }
    }

    /// The nearest level it can have.
    func nearest(to raw: Double) -> Int {
        guard max > min else { return min }
        let step = Swift.max(1, step)
        let steps = ((raw - Double(min)) / Double(step)).rounded()
        return min + Int(Swift.max(0, Swift.min(steps, Double((max - min) / step)))) * step
    }
}

public extension CardNode.Stepper {
    func text(_ level: Int) -> String {
        texts.indices.contains(level - min) ? texts[level - min] : "\(level)"
    }
}

public extension CardNode.Portion {
    /// For the value that is so many steps above the least one.
    func text(at step: Int) -> (amount: String, unit: String?)? {
        guard amounts.indices.contains(step) else { return nil }
        return (amounts[step], units.indices.contains(step) ? units[step] : nil)
    }
}

public extension CardNode.Course {
    /// With the minus of numbers, not with a hyphen.
    static func text(ofDegrees degrees: Int) -> String { degrees < 0 ? "−\(degrees.magnitude)" : "\(degrees)" }
}

public extension Card {
    /// Its first child, if that is one. It says what the title and the subtitle say.
    var cover: CardNode.Cover? { if case .cover(let cover)? = children.first { cover } else { nil } }

    /// Those that the rows of the cover's `hours` choose from.
    var pages: CardNode.Pages? {
        var pages: CardNode.Pages?
        walk { if pages == nil, case .pages(let own) = $0 { pages = own } }
        return pages
    }

    /// All that can stand there: its own, and those of the points of its courses.
    var covers: [CardNode.Cover] {
        guard let own = cover else { return [] }
        var covers = [own]
        walk { if case .course(let course) = $0 { covers += course.points.compactMap(\.cover) } }
        return covers
    }

    /// How far each stepper is above its least value, by its name.
    func steps(with values: [String: InputValue]) -> [String: Int] {
        var steps: [String: Int] = [:]
        walk { node in
            guard case .stepper(let stepper) = node, case .level(let level)? = values[stepper.name] ?? node.initialValue else { return }
            steps[stepper.name] = level - stepper.min
        }
        return steps
    }

    /// What every input holds before anything is touched, by the name of the input.
    var initialValues: [String: InputValue] {
        var values: [String: InputValue] = [:]
        walk { node in
            if let name = node.name, let value = node.initialValue { values[name] = value }
        }
        return values
    }

    /// `<ticked>/<all> <label>` when the inputs hold `values`. Counted is what can be
    /// ticked and whose name has `of` as its first segment.
    func text(of count: CardNode.Count, with values: [String: InputValue]) -> String {
        var (ticked, all) = (0, 0)
        walk { node in
            guard case .tick(let shown)? = node.initialValue, let name = node.name,
                  name.split(separator: ".", omittingEmptySubsequences: false).first?.elementsEqual(count.of) == true
            else { return }
            all += 1
            if case .tick(let isOn)? = values[name] { ticked += isOn ? 1 : 0 } else { ticked += shown ? 1 : 0 }
        }
        return "\(ticked)/\(all) \(count.label)"
    }

    /// Every piece of text that the card shows, in the order it stands in. Code and
    /// counts are left out.
    var visibleTexts: [String] {
        var texts = cover == nil ? [title, subtitle].compactMap(\.self) : []
        let steps = steps(with: [:])
        func add(_ node: CardNode) {
            if case .item(let item) = node, let portion = item.portion, let portion = portion.text(at: portion.of.map({ steps[$0] ?? 0 }) ?? 0) {
                texts += [portion.amount, portion.unit, item.title, item.subtitle].compactMap(\.self)
            } else {
                texts += node.ownTexts
            }
            // The buttons of an agenda stand among its other texts.
            if case .agenda = node { return }
            node.children.forEach(add)
        }
        children.forEach(add)
        return texts
    }

    /// Every input by its name, with all that says what it is about: its own words,
    /// and the headings and the row it stands in. Names are often only positions, so
    /// the same name on a newer card can be something else.
    var inputs: [(control: CardNode, name: String, about: [String])] {
        var inputs: [(CardNode, String, [String])] = []
        func go(_ nodes: [CardNode], _ around: [String]) {
            for node in nodes {
                var about = around
                switch node {
                case .section, .item, .disclosure: about += node.ownTexts + node.children.flatMap(\.codeTexts)
                default: break
                }
                if let name = node.name, node.isInput {
                    var own = about
                    if case .item = node {} else { own += node.ownTexts }
                    func add(_ nodes: [CardNode]) {
                        for node in nodes {
                            own += node.ownTexts + node.codeTexts
                            add(node.children)
                        }
                    }
                    add(node.children)
                    inputs.append((node, name, own))
                }
                go(node.children, about)
            }
        }
        go(children, [])
        return inputs
    }
}

private extension CardNode {
    var isInput: Bool {
        switch self {
        case .item(let item): item.checked != nil
        case .toggle, .slider, .stepper, .choice, .field: true
        default: false
        }
    }

    /// What a tick approves can be a change to a text.
    var codeTexts: [String] {
        switch self {
        case .code(_, let lines): lines.map { $0.map(\.text).joined() }
        case .diff(_, let lines): lines.map { "\($0.op) \($0.runs.map(\.text).joined())" }
        default: []
        }
    }

    var ownTexts: [String] {
        switch self {
        case .section(let title, _): [title].compactMap(\.self)
        case .item(let item): [item.title, item.subtitle, item.meta].compactMap(\.self)
        case .disclosure(let title, _, _): [title]
        case .text(let text, _, _): [text]
        case .badge(let badge): [badge.text]
        case .progress(_, _, let label): [label].compactMap(\.self)
        case .image(_, let alt, _): [alt]
        case .button(let button): [button.label]
        case .toggle(let toggle): [toggle.label]
        case .slider(let slider): [slider.label]
        case .stepper(let stepper): [stepper.label, stepper.text(stepper.value)]
        case .cover(let cover):
            [cover.over, cover.overNote, cover.figure, cover.title, cover.note].compactMap(\.self)
                + (cover.track.map { track in ([track.into] + track.stops.flatMap { [$0.label, $0.value] }).compactMap(\.self) } ?? [])
                + cover.figures.flatMap { [$0.label, $0.value, $0.unit].compactMap(\.self) }
        case .course(let course):
            [course.amountLabel, course.extraLabel].compactMap(\.self) + course.points.flatMap { point in
                let degrees = [point.high, point.low].map { $0.map { CardNode.Course.text(ofDegrees: $0) + "°" } }
                return ([point.label] + degrees + [point.amountText, point.extra]).compactMap(\.self)
            }
        case .choice(let choice): [choice.label]
        case .option(let option): [option.label]
        case .field(let field): [field.label]
        case .agenda(let entries): entries.flatMap { [$0.when, $0.whenNote, $0.title, $0.subtitle].compactMap(\.self) + $0.notes.map(\.text) + [$0.button?.label].compactMap(\.self) }
        case .people(let groups):
            groups.flatMap { group in ([group.label] + group.people.flatMap { [$0.name, $0.note] } + [group.more]).compactMap(\.self) }
        case .row, .grid, .split, .list, .code, .diff, .divider, .count, .unknown, .pages: []
        }
    }
}
