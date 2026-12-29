import Foundation

public extension Card {
    /// `nil` if `view` is no card at all. What is odd inside of it costs only that
    /// part, as this app may be older than the daemon that made the tree. The rules
    /// are those of `src/widget/tree.rs`, and `tests/fixtures/widgets` holds every
    /// host to them:
    ///
    /// - An element that is not known, or that lacks what it needs, keeps its children.
    /// - What is no element at all is left out, and costs its siblings nothing.
    /// - An unknown tone, role, aspect, token or icon is the plain one. An unknown
    ///   action disables its control.
    /// - Only the word `active` is active.
    init?(view: AnyCodable?) {
        guard let view, view.objectValue != nil else { return nil }
        do {
            title = try view.text("title")
            subtitle = try view.textIfAny("subtitle")
            group = try view.textIfAny("group")
        } catch {
            return nil
        }
        isActive = view["state"]?.stringValue == "active"
        children = CardNode.list(view["children"], depth: 1)
    }
}

public extension Card {
    /// In the place of a card that came without a tree: from an older daemon, or of a
    /// kind that is gone.
    init(unavailable title: String, note: String) {
        self.init(
            title: title.isEmpty ? note : title, isActive: true,
            children: title.isEmpty ? [] : [.text(note, role: .note, tone: .neutral)]
        )
    }
}

public extension WidgetSpec {
    /// `nil` from an older daemon.
    var card: Card? {
        var card = Card(view: view)
        card?.rev = rev
        return card
    }
}

/// An element that is not as it has to be.
private struct Unreadable: Error {}

private extension CardNode {
    /// Deeper than any daemon makes them (8), and far from where walking a tree
    /// overflows the stack. What is further down is left out.
    static let maxDepth = 32

    static func list(_ raw: AnyCodable?, depth: Int) -> [CardNode] {
        guard depth <= maxDepth, let raw = raw?.arrayValue else { return [] }
        return raw.compactMap { element in
            guard element.objectValue != nil else { return nil }
            let children = list(element["children"], depth: depth + 1)
            return (try? CardNode(element, children: children, depth: depth)) ?? .unknown(children)
        }
    }

    init(_ raw: AnyCodable, children: [CardNode], depth: Int) throws {
        switch try raw.text("type") {
        case "section": self = .section(title: try raw.textIfAny("title"), children)
        case "row": self = .row(children)
        case "grid": self = .grid(children)
        case "list": self = .list(numbered: try raw.flagIfAny("numbered") ?? false, children)
        case "item":
            self = .item(Item(
                title: try raw.text("title"),
                subtitle: try raw.textIfAny("subtitle"),
                meta: try raw.textIfAny("meta"),
                icon: raw.word("icon"),
                tone: raw.word("tone") ?? .neutral,
                url: try raw.textIfAny("url"),
                name: try raw.textIfAny("name"),
                checked: try raw.flagIfAny("checked"),
                action: try raw.action(),
                portion: try raw.present("portion").map(Portion.init),
                children: children
            ))
        case "disclosure":
            self = .disclosure(title: try raw.text("title"), isOpen: try raw.flagIfAny("open") ?? false, children)
        case "text":
            self = .text(try raw.text("text"), role: raw.word("role") ?? .body, tone: raw.word("tone") ?? .neutral)
        case "badge":
            self = .badge(Badge(text: try raw.text("text"), tone: raw.word("tone") ?? .neutral, icon: raw.word("icon")))
        case "code":
            self = .code(
                lang: try raw.textIfAny("lang"),
                lines: try raw.list("lines").map { line in
                    guard let runs = line.arrayValue else { throw Unreadable() }
                    return try runs.map(CodeRun.init)
                }
            )
        case "diff":
            self = .diff(lang: try raw.textIfAny("lang"), lines: try raw.list("lines").map {
                DiffLine(op: $0.word("op") ?? .same, runs: try $0.list("runs").map(CodeRun.init))
            })
        case "progress":
            self = .progress(
                value: try raw.number("value", 0...Int(UInt32.max)), max: try raw.number("max", 0...Int(UInt32.max)),
                label: try raw.textIfAny("label")
            )
        case "image":
            self = .image(
                url: try raw.text("url"), alt: try raw.textIfAny("alt") ?? "", aspect: raw.word("aspect") ?? .square
            )
        case "divider": self = .divider
        case "count": self = .count(Count(of: try raw.text("of"), label: try raw.text("label")))
        case "button":
            self = .button(Button(
                name: try raw.text("name"), label: try raw.text("label"), tone: raw.word("tone") ?? .neutral,
                icon: raw.word("icon"), action: try raw.action()
            ))
        case "toggle":
            self = .toggle(Toggle(
                name: try raw.text("name"), label: try raw.text("label"),
                checked: try raw.flagIfAny("checked") ?? false, action: try raw.action()
            ))
        case "slider":
            let level = Int(Int32.min)...Int(Int32.max)
            self = .slider(Slider(
                name: try raw.text("name"), label: try raw.text("label"),
                min: try raw.number("min", level), max: try raw.number("max", level),
                step: try raw.number("step", 0...Int(UInt32.max)), value: try raw.number("value", level),
                unit: try raw.textIfAny("unit"), action: try raw.action()
            ))
        case "choice":
            self = .choice(Choice(
                name: try raw.text("name"), label: try raw.text("label"), value: try raw.textIfAny("value"),
                action: try raw.action(),
                options: children.compactMap { if case .option(let option) = $0 { option } else { nil } }
            ))
        case "option": self = .option(Option(value: try raw.text("value"), label: try raw.text("label")))
        case "field":
            self = .field(Field(
                name: try raw.text("name"), label: try raw.text("label"), value: try raw.textIfAny("value"),
                action: try raw.action()
            ))
        case "cover": self = .cover(try Cover(raw))
        case "course":
            let points = try raw.list("points").map(Point.init)
            self = .course(Course(
                per: raw.word("per"), amountLabel: try raw.textIfAny("amount_label"), extraLabel: try raw.textIfAny("extra_label"),
                current: try raw.numberIfAny("current", 0...Int(UInt32.max)).flatMap { points.indices.contains($0) ? $0 : nil },
                points: points
            ))
        case "split": self = .split(children)
        case "pages":
            let pages = try raw.list("pages").map { page in
                guard page.objectValue != nil else { throw Unreadable() }
                return CardNode.list(page["children"], depth: depth + 1)
            }
            guard !pages.isEmpty else { throw Unreadable() }
            let current = try raw.numberIfAny("current", 0...Int(UInt32.max)) ?? 0
            self = .pages(Pages(current: pages.indices.contains(current) ? current : 0, pages: pages))
        case "agenda":
            self = .agenda(try raw.list("entries").map { entry in
                Entry(
                    when: try entry.textIfAny("when"), whenNote: try entry.textIfAny("when_note"), look: entry.word("look") ?? .solid,
                    lane: try entry.numberIfAny("lane", 0...Int(UInt32.max)) ?? 0, isFaint: try entry.flagIfAny("faint") ?? false,
                    isJourney: try entry.flagIfAny("journey") ?? false,
                    title: try entry.text("title"), subtitle: try entry.textIfAny("subtitle"),
                    notes: try entry.list("notes").map { Badge(text: try $0.text("text"), tone: $0.word("tone") ?? .neutral, icon: $0.word("icon")) },
                    url: try entry.textIfAny("url"),
                    button: try entry.present("button").map {
                        Button(name: try $0.text("name"), label: try $0.text("label"), tone: $0.word("tone") ?? .neutral, icon: $0.word("icon"), action: try $0.action())
                    }
                )
            })
        case "people":
            self = .people(try raw.list("groups").map { group in
                PeopleGroup(
                    label: try group.text("label"), answer: group.word("answer") ?? .open,
                    people: try group.list("people").map {
                        Person(name: try $0.text("name"), initials: try $0.text("initials"), note: try $0.textIfAny("note"))
                    }, more: try group.textIfAny("more")
                )
            })
        case "stepper":
            let level = Int(Int32.min)...Int(Int32.max)
            self = .stepper(Stepper(
                name: try raw.text("name"), label: try raw.text("label"), value: try raw.number("value", level),
                min: try raw.number("min", level), max: try raw.number("max", level), texts: try raw.texts("texts")
            ))
        default: throw Unreadable()
        }
    }
}

private extension CardNode.Cover {
    init(_ raw: AnyCodable) throws {
        guard raw.objectValue != nil else { throw Unreadable() }
        self.init(
            scene: raw.word("scene"), url: try raw.textIfAny("url"), isStored: try raw.flagIfAny("stored") ?? false, alt: try raw.textIfAny("alt") ?? "",
            over: try raw.textIfAny("over"), overNote: try raw.textIfAny("over_note"), figure: try raw.textIfAny("figure"),
            title: try raw.textIfAny("title"), note: try raw.textIfAny("note"),
            figures: try raw.list("figures").map {
                CardNode.Figure(label: try $0.text("label"), value: try $0.text("value"), unit: try $0.textIfAny("unit"))
            },
            track: try raw.present("track").map { track in
                CardNode.Track(
                    into: try track.textIfAny("into"), state: track.word("state") ?? .open, isDraft: try track.flagIfAny("draft") ?? false,
                    stops: try track.list("stops").map {
                        CardNode.Stop(label: try $0.text("label"), value: try $0.textIfAny("value"), state: $0.word("state") ?? .plain)
                    }
                )
            },
            hours: try raw.present("hours").map(CardNode.Hours.init)
        )
    }
}

private extension CardNode.Hours {
    init(_ raw: AnyCodable) throws {
        let rows = try raw.list("rows"), last = max(rows.count - 1, 0)
        let any = -100_000...100_000
        self.init(
            from: try raw.number("from", any), to: try raw.number("to", any), now: try raw.numberIfAny("now", any),
            nowText: try raw.textIfAny("now_text"),
            ticks: try raw.list("ticks").map { Tick(at: try $0.number("at", any), text: try $0.text("text")) },
            rows: try rows.map { row in
                Row(
                    label: try row.textIfAny("label"), note: try row.textIfAny("note"), isToday: try row.flagIfAny("today") ?? false,
                    spans: try row.list("spans").map {
                        Span(
                            from: try $0.number("from", any), to: try $0.number("to", any), lane: try $0.numberIfAny("lane", 0...Int(UInt32.max)) ?? 0,
                            lanes: try $0.numberIfAny("lanes", 1...Int(UInt32.max)) ?? 1, look: $0.word("look") ?? .solid, title: try $0.textIfAny("title"),
                            isOpen: try $0.flagIfAny("open") ?? false, isFaint: try $0.flagIfAny("faint") ?? false
                        )
                    }, aside: try row.textIfAny("aside")
                )
            },
            panes: try raw.list("panes").map {
                let first = try $0.number("first", 0...last)
                return Pane(
                    first: first, last: try $0.number("last", first...last), title: try $0.text("title"),
                    look: $0.word("look") ?? .solid, begins: try $0.flagIfAny("begins") ?? true, ends: try $0.flagIfAny("ends") ?? true
                )
            }
        )
    }
}

private extension CardNode.Point {
    init(_ raw: AnyCodable) throws {
        let degrees = Int(Int32.min)...Int(Int32.max)
        self.init(
            label: try raw.text("label"), sky: raw.word("sky"), low: try raw.numberIfAny("low", degrees),
            high: try raw.numberIfAny("high", degrees), amount: try raw.numberIfAny("amount", 0...Int(UInt32.max)),
            amountText: try raw.textIfAny("amount_text"), extra: try raw.textIfAny("extra"), tone: raw.word("tone") ?? .neutral,
            cover: try raw.present("cover").map(CardNode.Cover.init)
        )
    }
}

private extension CardNode.Portion {
    init(_ raw: AnyCodable) throws {
        self.init(of: try raw.textIfAny("of"), amounts: try raw.texts("amounts"), units: try raw.texts("units"))
    }
}

private extension CodeRun {
    init(_ raw: AnyCodable) throws {
        self.init(token: raw.word("token") ?? .fg, text: try raw.text("text"))
    }
}

private extension AnyCodable {
    func text(_ key: String) throws -> String {
        guard let text = self[key]?.stringValue else { throw Unreadable() }
        return text
    }

    func textIfAny(_ key: String) throws -> String? {
        try present(key) == nil ? nil : text(key)
    }

    func flagIfAny(_ key: String) throws -> Bool? {
        guard let raw = present(key) else { return nil }
        guard let flag = raw.boolValue else { throw Unreadable() }
        return flag
    }

    func number(_ key: String, _ range: ClosedRange<Int>) throws -> Int {
        guard let number = self[key]?.intValue, range.contains(number) else { throw Unreadable() }
        return number
    }

    func numberIfAny(_ key: String, _ range: ClosedRange<Int>) throws -> Int? {
        try present(key) == nil ? nil : number(key, range)
    }

    func texts(_ key: String) throws -> [String] {
        try list(key).map {
            guard let text = $0.stringValue else { throw Unreadable() }
            return text
        }
    }

    func list(_ key: String) throws -> [AnyCodable] {
        guard let raw = present(key) else { return [] }
        guard let list = raw.arrayValue else { throw Unreadable() }
        return list
    }

    func word<Word: RawRepresentable>(_ key: String) -> Word? where Word.RawValue == String {
        self[key]?.stringValue.flatMap(Word.init)
    }

    func action() throws -> CardAction? {
        guard let raw = present("action") else { return nil }
        return switch try raw.text("type") {
        case "prompt": .prompt(try raw.text("text"))
        case "compose": .compose(try raw.textIfAny("text") ?? "", hint: try raw.textIfAny("hint"))
        case "url": .url(try raw.text("url"))
        case "submit": .submit(try raw.text("text"))
        // From a daemon before `sends`, nothing says so.
        case "host": .host(id: try raw.text("id"), sends: raw["sends"]?.boolValue ?? false)
        default: .unknown
        }
    }

    func present(_ key: String) -> AnyCodable? {
        guard let value = self[key], !value.isNull else { return nil }
        return value
    }
}
