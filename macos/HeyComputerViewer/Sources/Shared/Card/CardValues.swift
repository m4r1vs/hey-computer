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

public extension Card {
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
        var texts = [title, subtitle].compactMap(\.self)
        walk { texts += $0.ownTexts }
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
        case .toggle, .slider, .choice, .field: true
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
        case .choice(let choice): [choice.label]
        case .option(let option): [option.label]
        case .field(let field): [field.label]
        case .row, .grid, .list, .code, .diff, .divider, .count, .unknown: []
        }
    }
}
