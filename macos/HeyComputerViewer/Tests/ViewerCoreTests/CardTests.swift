import Foundation
@testable import ViewerShared
import XCTest

/// The cards of `tests/fixtures/widgets`, which every host has to read alike.
final class CardTests: XCTestCase {
    private struct Fixture {
        let name: String
        let raw: AnyCodable
        let card: Card
    }

    private static let repository = URL(fileURLWithPath: #filePath)
        .appendingPathComponent("../../../../../").standardizedFileURL

    private func json(_ path: String) throws -> AnyCodable {
        try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: Self.repository.appendingPathComponent(path)))
    }

    private func fixtures(_ groups: String...) throws -> [Fixture] {
        try groups.flatMap { group in
            let folder = "tests/fixtures/widgets/\(group)"
            let files = try FileManager.default
                .contentsOfDirectory(atPath: Self.repository.appendingPathComponent(folder).path)
                .filter { $0.hasSuffix(".json") }.sorted()
            XCTAssertFalse(files.isEmpty)
            return try files.map { file in
                let raw = try json("\(folder)/\(file)")
                return Fixture(name: "\(group)/\(file)", raw: raw, card: try XCTUnwrap(Card(view: raw["view"]), file))
            }
        }
    }

    private func values(_ raw: AnyCodable?) throws -> [String: InputValue] {
        try XCTUnwrap(raw?.objectValue).mapValues { try XCTUnwrap(InputValue($0)) }
    }

    private func counts(_ card: Card, _ values: [String: InputValue]) -> [String] {
        var texts: [String] = []
        card.walk { if case .count(let count) = $0 { texts.append(card.text(of: count, with: values)) } }
        return texts
    }

    private func control(_ name: String, in card: Card) -> CardNode? {
        var found: CardNode?
        card.walk { if $0.name == name { found = $0 } }
        return found
    }

    /// Writes a card as the daemon does. What comes out equal has been read whole.
    private func written(_ card: Card) -> AnyCodable {
        func object(_ pairs: [String: AnyCodable?]) -> AnyCodable {
            // A `nil` in there can also be the literal of `AnyCodable`.
            .object(pairs.compactMapValues { $0?.isNull == false ? $0 : nil })
        }
        func text(_ text: String?) -> AnyCodable? { text.map(AnyCodable.string) }
        func tone(_ tone: Tone) -> AnyCodable? { tone == .neutral ? nil : .string(tone.rawValue) }
        func runs(_ runs: [CodeRun]) -> AnyCodable {
            .array(runs.map { object(["token": .string($0.token.rawValue), "text": .string($0.text)]) })
        }
        func action(_ action: CardAction?) -> AnyCodable? {
            switch action {
            case nil: nil
            case .prompt(let words): object(["type": "prompt", "text": .string(words)])
            case .compose(let words, let hint): object(["type": "compose", "text": .string(words), "hint": text(hint)])
            case .url(let url): object(["type": "url", "url": .string(url)])
            case .submit(let words): object(["type": "submit", "text": .string(words)])
            case .host(let id, let sends): object(["type": "host", "id": .string(id), "sends": sends ? .bool(true) : nil])
            case .unknown: "unknown"
            }
        }
        func list(_ nodes: [CardNode]) -> AnyCodable { .array(nodes.map(write)) }
        func number(_ number: Int?) -> AnyCodable? { number.map { .int(Int64($0)) } }
        func write(_ cover: CardNode.Cover, type: AnyCodable? = nil) -> AnyCodable {
            object([
                "type": type, "scene": text(cover.scene?.rawValue), "url": text(cover.url),
                "stored": cover.isStored ? true : nil,
                "alt": cover.alt.isEmpty ? nil : .string(cover.alt), "over": text(cover.over), "over_note": text(cover.overNote),
                "figure": text(cover.figure), "title": text(cover.title), "note": text(cover.note),
                "figures": cover.figures.isEmpty ? nil : .array(cover.figures.map {
                    object(["label": .string($0.label), "value": .string($0.value), "unit": text($0.unit)])
                }),
                "track": cover.track.map { track in
                    object([
                        "into": text(track.into), "state": .string(track.state.rawValue), "draft": flag(track.isDraft),
                        "stops": .array(track.stops.map {
                            object(["label": .string($0.label), "value": text($0.value), "state": .string($0.state.rawValue)])
                        }),
                    ])
                },
                "hours": cover.hours.map(write),
            ])
        }
        func flag(_ isSet: Bool) -> AnyCodable? { isSet ? .bool(true) : nil }
        func write(_ hours: CardNode.Hours) -> AnyCodable {
            func some(_ list: [AnyCodable]) -> AnyCodable? { list.isEmpty ? nil : .array(list) }
            return object([
                "from": number(hours.from), "to": number(hours.to), "now": number(hours.now), "now_text": text(hours.nowText),
                "ticks": some(hours.ticks.map { object(["at": number($0.at), "text": .string($0.text)]) }),
                "rows": some(hours.rows.map { row in
                    object([
                        "label": text(row.label), "note": text(row.note), "today": flag(row.isToday), "aside": text(row.aside),
                        "spans": .array(row.spans.map { span in
                            object([
                                "from": number(span.from), "to": number(span.to), "lane": span.lane == 0 ? nil : number(span.lane),
                                "lanes": span.lanes == 1 ? nil : number(span.lanes), "look": .string(span.look.rawValue),
                                "title": text(span.title), "open": flag(span.isOpen), "faint": flag(span.isFaint),
                            ])
                        }),
                    ])
                }),
                "panes": some(hours.panes.map { pane in
                    object([
                        "first": number(pane.first), "last": number(pane.last), "title": .string(pane.title), "look": .string(pane.look.rawValue),
                        "begins": pane.begins ? nil : .bool(false), "ends": pane.ends ? nil : .bool(false),
                    ])
                }),
            ])
        }
        func write(_ node: CardNode) -> AnyCodable {
            switch node {
            case .section(let title, let children):
                object(["type": "section", "title": text(title), "children": list(children)])
            case .row(let children): object(["type": "row", "children": list(children)])
            case .agenda(let entries):
                object(["type": "agenda", "entries": .array(entries.map { entry in
                    object([
                        "when": text(entry.when), "when_note": text(entry.whenNote), "look": .string(entry.look.rawValue),
                        "lane": entry.lane == 0 ? nil : number(entry.lane), "faint": flag(entry.isFaint), "journey": flag(entry.isJourney),
                        "title": .string(entry.title), "subtitle": text(entry.subtitle), "url": text(entry.url),
                        "notes": entry.notes.isEmpty ? nil : .array(entry.notes.map {
                            object(["text": .string($0.text), "icon": text($0.icon?.rawValue), "tone": tone($0.tone)])
                        }),
                        "button": entry.button.map { write(.button($0)) },
                    ])
                })])
            case .people(let groups):
                object(["type": "people", "groups": .array(groups.map { group in
                    object([
                        "label": .string(group.label), "answer": .string(group.answer.rawValue), "more": text(group.more),
                        "people": .array(group.people.map {
                            object(["name": .string($0.name), "initials": .string($0.initials), "note": text($0.note)])
                        }),
                    ])
                })])
            case .pages(let pages):
                object([
                    "type": "pages", "current": number(pages.current),
                    "pages": .array(pages.pages.map { object(["children": list($0)]) }),
                ])
            case .grid(let children): object(["type": "grid", "children": list(children)])
            case .split(let children): object(["type": "split", "children": list(children)])
            case .list(let isNumbered, let children):
                object(["type": "list", "numbered": isNumbered ? .bool(true) : nil, "children": list(children)])
            case .item(let item):
                object([
                    "type": "item", "title": .string(item.title), "subtitle": text(item.subtitle), "meta": text(item.meta),
                    "icon": text(item.icon?.rawValue), "tone": tone(item.tone), "url": text(item.url),
                    "name": text(item.name), "checked": item.checked.map(AnyCodable.bool), "action": action(item.action),
                    "portion": item.portion.map { portion in
                        object([
                            "of": text(portion.of), "amounts": .array(portion.amounts.map(AnyCodable.string)),
                            "units": portion.units.isEmpty ? nil : .array(portion.units.map(AnyCodable.string)),
                        ])
                    },
                    "children": item.children.isEmpty ? nil : list(item.children),
                ])
            case .disclosure(let title, let isOpen, let children):
                object([
                    "type": "disclosure", "title": .string(title), "open": isOpen ? .bool(true) : nil,
                    "children": list(children),
                ])
            case .text(let words, let role, let its):
                object([
                    "type": "text", "text": .string(words), "role": role == .body ? nil : .string(role.rawValue),
                    "tone": tone(its),
                ])
            case .badge(let badge):
                object([
                    "type": "badge", "text": .string(badge.text), "tone": tone(badge.tone),
                    "icon": text(badge.icon?.rawValue),
                ])
            case .code(let lang, let lines):
                object(["type": "code", "lang": text(lang), "lines": lines.isEmpty ? nil : .array(lines.map(runs))])
            case .diff(let lang, let lines):
                object([
                    "type": "diff", "lang": text(lang), "lines": lines.isEmpty ? nil : .array(lines.map {
                        object(["op": .string($0.op.rawValue), "runs": runs($0.runs)])
                    }),
                ])
            case .progress(let value, let max, let label):
                object(["type": "progress", "value": .int(Int64(value)), "max": .int(Int64(max)), "label": text(label)])
            case .image(let url, let alt, let aspect):
                object([
                    "type": "image", "url": .string(url), "alt": .string(alt),
                    "aspect": aspect == .square ? nil : .string(aspect.rawValue),
                ])
            case .divider: object(["type": "divider"])
            case .count(let count): object(["type": "count", "of": .string(count.of), "label": .string(count.label)])
            case .button(let button):
                object([
                    "type": "button", "name": .string(button.name), "label": .string(button.label),
                    "tone": tone(button.tone), "icon": text(button.icon?.rawValue), "action": action(button.action),
                ])
            case .toggle(let toggle):
                object([
                    "type": "toggle", "name": .string(toggle.name), "label": .string(toggle.label),
                    "checked": .bool(toggle.checked), "action": action(toggle.action),
                ])
            case .slider(let slider):
                object([
                    "type": "slider", "name": .string(slider.name), "label": .string(slider.label),
                    "min": .int(Int64(slider.min)), "max": .int(Int64(slider.max)), "step": .int(Int64(slider.step)),
                    "value": .int(Int64(slider.value)), "unit": text(slider.unit), "action": action(slider.action),
                ])
            case .stepper(let stepper):
                object([
                    "type": "stepper", "name": .string(stepper.name), "label": .string(stepper.label),
                    "min": .int(Int64(stepper.min)), "max": .int(Int64(stepper.max)), "value": .int(Int64(stepper.value)),
                    "texts": .array(stepper.texts.map(AnyCodable.string)),
                ])
            case .cover(let cover): write(cover, type: "cover")
            case .course(let course):
                object([
                    "type": "course", "per": text(course.per?.rawValue), "amount_label": text(course.amountLabel), "extra_label": text(course.extraLabel),
                    "current": number(course.current), "points": .array(course.points.map { point in
                        object([
                            "label": .string(point.label), "sky": text(point.sky?.rawValue), "low": number(point.low),
                            "high": number(point.high), "amount": number(point.amount), "amount_text": text(point.amountText),
                            "extra": text(point.extra), "tone": tone(point.tone), "cover": point.cover.map { write($0) },
                        ])
                    }),
                ])
            case .choice(let choice):
                object([
                    "type": "choice", "name": .string(choice.name), "label": .string(choice.label),
                    "value": text(choice.value), "action": action(choice.action),
                    "children": list(choice.options.map(CardNode.option)),
                ])
            case .option(let option):
                object(["type": "option", "value": .string(option.value), "label": .string(option.label)])
            case .field(let field):
                object([
                    "type": "field", "name": .string(field.name), "label": .string(field.label),
                    "value": text(field.value), "action": action(field.action),
                ])
            case .unknown: "unknown"
            }
        }
        return object([
            "title": .string(card.title), "subtitle": text(card.subtitle), "group": text(card.group),
            "state": .string(card.isActive ? "active" : "done"), "children": list(card.children),
        ])
    }

    /// What a cover, a course, a stepper and those after them bring for older apps is not read.
    private func withoutFallbacks(_ raw: AnyCodable) -> AnyCodable {
        if let list = raw.arrayValue { return .array(list.map(withoutFallbacks)) }
        guard var fields = raw.objectValue else { return raw }
        if ["cover", "course", "stepper", "agenda", "people", "pages"].contains(fields["type"]?.stringValue) { fields["children"] = nil }
        return .object(fields.mapValues(withoutFallbacks))
    }

    func testAKnownCardIsReadWhole() throws {
        for fixture in try fixtures("expand", "authored") {
            XCTAssertEqual(written(fixture.card), withoutFallbacks(try XCTUnwrap(fixture.raw["view"])), fixture.name)
        }
    }

    func testAnUnknownCardIsStillShown() throws {
        for fixture in try fixtures("tolerant") {
            let texts = fixture.raw["texts"]?.arrayValue?.compactMap(\.stringValue)
            XCTAssertEqual(fixture.card.visibleTexts, texts, fixture.name)
            XCTAssertEqual(fixture.card.isActive, fixture.raw["state"] == "active", fixture.name)
            var disabled: [String] = []
            fixture.card.walk { if $0.action == .unknown, let name = $0.name { disabled.append(name) } }
            XCTAssertEqual(disabled, fixture.raw["disabled"]?.arrayValue?.compactMap(\.stringValue), fixture.name)
        }
    }

    func testAnElementThatCannotBeReadKeepsItsChildren() {
        let inside: AnyCodable = ["type": "text", "text": "Inside"]
        let broken: [AnyCodable] = [
            ["type": "item", "title": "a", "subtitle": 5, "children": [inside]],
            ["type": "item", "title": "a", "action": ["type": "prompt"], "children": [inside]],
            ["type": "section", "title": ["a"], "children": [inside]],
            ["type": "choice", "name": "a", "children": [inside]],
        ]
        for node in broken {
            let card = Card(view: ["title": "t", "state": "active", "children": [node]])
            XCTAssertEqual(card?.children, [.unknown([.text("Inside", role: .body, tone: .neutral)])])
        }
        for (key, value) in [("max", AnyCodable.int(1 << 40)), ("step", -1), ("value", "3")] {
            var slider: [String: AnyCodable] = [
                "type": "slider", "name": "a", "label": "a", "min": 0, "max": 9, "step": 1, "value": 3,
            ]
            XCTAssertEqual(Card(view: ["title": "t", "children": [.object(slider)]])?.children.first?.name, "a")
            slider[key] = value
            XCTAssertEqual(Card(view: ["title": "t", "children": [.object(slider)]])?.children, [.unknown([])], key)
        }
        XCTAssertNil(Card(view: ["state": "active"]))
        XCTAssertNil(Card(view: "text"))
        XCTAssertNil(Card(view: nil))
        var deep = inside
        for _ in 0..<2_000 { deep = ["type": "list", "children": [deep]] }
        XCTAssertNotNil(Card(view: ["title": "t", "children": [deep]]))
    }

    /// Two days and an hour, a stepper and what follows it.
    private static func template(rain: String = "4") -> Card {
        func point(_ label: String, high: AnyCodable?, cover: String?) -> AnyCodable {
            var point: [String: AnyCodable] = ["label": .string(label), "sky": "hail"]
            point["high"] = high
            point["cover"] = cover.map { ["scene": "rain", "title": .string($0)] }
            return .object(point)
        }
        let old: AnyCodable = ["type": "text", "text": "For older apps"]
        return Card(view: ["title": "Weather in Lund", "subtitle": "Today", "state": "active", "children": [
            ["type": "cover", "scene": "lava", "over": "Lund", "figure": "7°", "title": "Rain", "figures": [
                ["label": "Rain", "value": .string(rain), "unit": "mm"],
            ], "children": [old]],
            ["type": "course", "amount_label": "Rain in mm", "current": 0, "children": [old], "points": [
                point("Today", high: 7, cover: nil), point("Tue", high: nil, cover: "Fog"), point("Wed", high: -2, cover: "Snow"),
            ]],
            ["type": "disclosure", "title": "Hours", "children": [
                ["type": "course", "children": [old], "points": [point("9", high: 5, cover: "Sun"), point("12", high: 6, cover: nil)]],
            ]],
            ["type": "stepper", "name": "cups", "label": "Cups", "value": 2, "min": 1, "max": 3, "texts": ["1 cup", "2 cups", "3 cups"], "children": [old]],
            ["type": "list", "numbered": true, "children": [
                ["type": "item", "title": "Flour", "meta": "900 g", "portion": ["of": "cups", "amounts": ["450", "900", "1½"], "units": ["g", "g", "kg"]]],
                ["type": "item", "title": "Salt", "meta": "some", "portion": ["amounts": ["some"]]],
            ]],
        ]])!
    }

    /// In the order of `visible_texts` in Rust, without the title that the cover says, and without
    /// what is only there for older apps.
    func testATemplateSaysEachThingOnce() {
        XCTAssertEqual(Self.template().visibleTexts, [
            "Lund", "7°", "Rain", "Rain", "4", "mm", "Rain in mm", "Today", "7°", "Tue", "Wed", "−2°", "Hours", "9", "5°", "12", "6°",
            "Cups", "2 cups", "900", "g", "Flour", "some", "Salt",
        ])
    }

    /// What has a word that this app does not know is there without it, and what cannot be read is
    /// what it is for older apps.
    func testATemplateFromANewerDaemonIsStillShown() throws {
        let card = Self.template()
        XCTAssertEqual(card.cover?.title, "Rain")
        XCTAssertNil(card.cover?.scene)
        XCTAssertEqual(try courses(card)[0].points.map(\.sky), [nil, nil, nil])
        XCTAssertEqual(try courses(card)[0].points.map(\.high), [7, nil, -2])
        let old: AnyCodable = ["type": "text", "text": "Old"]
        for broken in [
            ["type": "cover", "title": 5, "children": [old]], ["type": "course", "points": [["label": "a", "high": "7"]], "children": [old]],
            ["type": "stepper", "name": "a", "label": "a", "value": 1, "min": 1, "max": 2, "texts": [1], "children": [old]],
        ] as [AnyCodable] {
            XCTAssertEqual(Card(view: ["title": "t", "children": [broken]])?.children, [.unknown([.text("Old", role: .body, tone: .neutral)])])
        }
    }

    /// Three days, of which the second is shown first. `note` is that of the last one.
    private static func week(current: AnyCodable = 1, note: String = "6") -> Card {
        let old: AnyCodable = ["type": "text", "text": "For older apps"]
        func page(_ day: String, _ entries: [AnyCodable]) -> AnyCodable {
            ["children": [["type": "section", "title": .string(day), "children": [["type": "agenda", "entries": .array(entries), "children": [old]]]]]]
        }
        return Card(view: ["title": "Week 1", "state": "active", "children": [
            ["type": "cover", "figure": "1", "title": "Quiet", "children": [old], "hours": [
                "from": 480, "to": 1_200, "now": 600, "ticks": [["at": 540, "text": "9"]], "rows": [
                    ["label": "Mon", "note": "4", "spans": [["from": 540, "to": 600, "look": "solid", "title": "Stand-up"]]],
                    ["label": "Tue", "note": "5", "today": true, "aside": "Birthday", "spans": [["from": 700, "to": 760, "look": "sideways"]]],
                    ["label": "Wed", "note": .string(note), "spans": []],
                ], "panes": [["first": 1, "last": 2, "title": "Fair", "look": "clear", "ends": false]],
            ]],
            ["type": "pages", "current": current, "children": [old], "pages": [
                page("Monday", [
                    ["when": "9:00", "when_note": "10:00", "look": "solid", "title": "Stand-up", "subtitle": "Room Elbe", "url": "https://example.org/1",
                     "notes": [["text": "Moved", "tone": "warn"]],
                     "button": ["type": "button", "name": "join.0", "label": "Join", "action": ["type": "url", "url": "https://example.org/call"]]],
                    ["look": "free", "title": "2 h free"],
                ]),
                page("Tuesday", [["when": "20:40", "look": "clear", "journey": true, "title": "Night train"]]),
                ["children": [["type": "text", "text": "Nothing"], ["type": "people", "children": [old], "groups": [
                    ["label": "Coming", "answer": "yes", "people": [["name": "Ida Falk", "initials": "IF", "note": "from ten"]], "more": "+2"],
                ]]]],
            ]],
        ]])!
    }

    /// Each page can be shown, so it is all there for copying and searching. The hours are a drawing
    /// of what the pages say.
    func testAllPagesHaveTheirWordsAndActions() {
        let card = Self.week()
        XCTAssertEqual(card.visibleTexts, [
            "1", "Quiet", "Monday", "9:00", "10:00", "Stand-up", "Room Elbe", "Moved", "Join", "2 h free", "Tuesday", "20:40", "Night train",
            "Nothing", "Coming", "Ida Falk", "from ten", "+2",
        ])
        XCTAssertEqual(control("join.0", in: card)?.action, .url("https://example.org/call"))
        XCTAssertEqual(card.cover?.hours?.rows[1].spans.first?.look, .solid, "a word of a newer daemon")
        XCTAssertEqual(card.cover?.hours?.panes.first?.begins, true)
        XCTAssertEqual(card.cover?.hours?.panes.first?.ends, false)
    }

    @MainActor
    func testARowChoosesItsPage() {
        let card = Self.week(), input = CardInput()
        XCTAssertEqual(input.page(of: card), 1)
        input.choose(row: 0, of: card)
        XCTAssertEqual(input.page(of: card), 0)
        input.choose(row: 2, of: card)
        XCTAssertEqual(input.page(of: card), 2)
        XCTAssertEqual(input.page(of: Self.week(current: 0)), 2, "a newer card of the same days takes nothing back")
        XCTAssertEqual(input.page(of: Self.week(note: "13")), 1, "another week does")
        input.choose(row: 2, of: card)
        XCTAssertEqual(input.page(of: card), 1, "pressed again")
        input.choose(row: 1, of: card)
        XCTAssertEqual(input.page(of: card), 1)
        input.choose(row: 7, of: card)
        XCTAssertEqual(input.page(of: card), 1)
        XCTAssertTrue(input.values(in: card).isEmpty, "it is no change of the card")
        XCTAssertNil(input.page(of: Self.template()))
        XCTAssertEqual(input.page(of: Self.week(current: 9)), 0)
    }

    /// A page may belong to no row.
    @MainActor
    func testAPageAfterTheRowsComesBack() throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "children": [
            ["type": "cover", "title": "a", "hours": ["from": 0, "to": 600, "rows": [["label": "Mon"], ["label": "Tue"]]]],
            ["type": "pages", "current": 2, "pages": [["children": []], ["children": []], ["children": [["type": "text", "text": "All"]]]]],
        ]])), input = CardInput()
        XCTAssertEqual(input.page(of: card), 2)
        input.choose(row: 2, of: card)
        input.choose(row: 0, of: card)
        XCTAssertEqual(input.page(of: card), 0)
        input.choose(row: 0, of: card)
        XCTAssertEqual(input.page(of: card), 2)
    }

    func testAStopIsPassedWithWarnings() throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "children": [["type": "cover", "title": "Ready", "figures": [["label": "Files", "value": "3"]], "track": [
            "into": "main", "state": "sideways",
            "stops": [["label": "Pipeline", "value": "2 warnings", "state": "warn"], ["label": "Threads", "state": "sideways"]],
        ]]]]))
        XCTAssertEqual(card.cover?.track?.stops.map(\.state), [.warn, .plain])
        XCTAssertEqual(card.cover?.track?.state, .open)
        for (word, state) in [("done", .done), ("warn", .open), ("plain", .open)] as [(String, CardNode.EndState)] {
            let card = Card(view: ["title": "a", "children": [["type": "cover", "title": "b", "track": ["state": .string(word), "stops": []]]]])
            XCTAssertEqual(card?.cover?.track?.state, state, "nothing has arrived that does not say so")
        }
        XCTAssertEqual(card.visibleTexts, ["Ready", "main", "Pipeline", "2 warnings", "Threads", "Files", "3"])
    }

    private func courses(_ card: Card) throws -> [CardNode.Course] {
        var courses: [CardNode.Course] = []
        card.walk { if case .course(let course) = $0 { courses.append(course) } }
        XCTAssertEqual(courses.count, 2)
        return courses
    }

    @MainActor
    func testAStepperPicksAmountsAndUnits() throws {
        let card = Self.template(), input = CardInput(), stepper = try XCTUnwrap(control("cups", in: card))
        guard case .list(true, let items) = card.children[4], case .item(let flour) = items[0], case .item(let salt) = items[1] else { return XCTFail() }
        func flourNow() -> [String?] {
            let text = flour.portion?.text(at: card.steps(with: input.values(in: card))["cups"] ?? -1)
            return [text?.amount, text?.unit]
        }
        XCTAssertEqual(flourNow(), ["900", "g"])
        input.set(.level(3), of: stepper, in: card)
        XCTAssertEqual(flourNow(), ["1½", "kg"])
        input.set(.level(4), of: stepper, in: card)
        XCTAssertEqual(flourNow(), ["1½", "kg"])
        XCTAssertNil(flour.portion?.text(at: 3))
        XCTAssertEqual(salt.portion?.text(at: 0)?.amount, "some")
        XCTAssertNil(salt.portion?.text(at: 0)?.unit)
    }

    @MainActor
    func testOnePointOfACardIsChosen() throws {
        let card = Self.template(), input = CardInput(), days = try courses(card)[0], hours = try courses(card)[1]
        func now(_ card: Card) -> [String?] {
            [input.cover(of: card)?.title, input.marked(in: days, of: card).map(String.init), input.marked(in: hours, of: card).map(String.init)]
        }
        XCTAssertEqual(now(card), ["Rain", "0", nil])
        input.choose(2, in: days, of: card)
        XCTAssertEqual(now(card), ["Snow", "2", nil])
        input.choose(1, in: days, of: card)
        XCTAssertEqual(now(card), ["Fog", "1", nil])
        input.choose(1, in: days, of: card)
        XCTAssertEqual(now(card), ["Rain", "0", nil], "pressed again")
        input.choose(0, in: hours, of: card)
        XCTAssertEqual(now(card), ["Sun", nil, "0"], "only one in both")
        input.choose(1, in: hours, of: card)
        XCTAssertEqual(now(card), ["Sun", nil, "0"], "nothing to show for it")
        input.choose(0, in: days, of: card)
        XCTAssertEqual(now(card), ["Rain", "0", nil], "what the card is about")
        // Newer numbers beside the course take nothing back, and another course does.
        input.choose(2, in: days, of: card)
        XCTAssertEqual(now(Self.template(rain: "5")), ["Snow", "2", nil])
        let other = Card(view: ["title": "t", "children": [["type": "cover", "title": "Now"]]])!
        XCTAssertEqual(input.cover(of: other)?.title, "Now")
        XCTAssertTrue(input.values(in: card).values.allSatisfy { $0 == .level(2) }, "it is no change of the card")
    }

    func testAHostActionSaysWhetherItSends() {
        func action(_ sends: AnyCodable?) -> CardAction? {
            var raw: [String: AnyCodable] = ["type": "host", "id": "plan.confirm"]
            raw["sends"] = sends
            let button: AnyCodable = ["type": "button", "name": "a", "label": "a", "action": .object(raw)]
            return Card(view: ["title": "t", "children": [button]])?.children.first?.action
        }
        XCTAssertEqual(action(true), .host(id: "plan.confirm", sends: true))
        XCTAssertEqual(action(nil), .host(id: "plan.confirm", sends: false))
        XCTAssertEqual(action("yes"), .host(id: "plan.confirm", sends: false))
    }

    // MARK: Values

    func testInputsHoldWhatTheDaemonSays() throws {
        for fixture in try fixtures("expand", "authored") {
            XCTAssertEqual(fixture.card.initialValues, try values(fixture.raw["values"]), fixture.name)
            for value in fixture.card.initialValues { XCTAssertEqual(InputValue(value.value.raw), value.value) }
        }
    }

    @MainActor
    func testCountsFollowTheInputs() throws {
        var (taken, refused) = (0, 0)
        for fixture in try fixtures("expand", "authored") {
            for vector in fixture.raw["vectors"]?.arrayValue ?? [] {
                let changed = try values(vector["values"])
                let input = CardInput()
                for (name, value) in changed {
                    input.set(value, of: try XCTUnwrap(control(name, in: fixture.card)), in: fixture.card)
                }
                let values = input.values(in: fixture.card)
                if let counts = vector["counts"]?.arrayValue?.compactMap(\.stringValue) {
                    taken += 1
                    XCTAssertEqual(counts, self.counts(fixture.card, values), fixture.name)
                    XCTAssertEqual(values, fixture.card.initialValues.merging(changed) { $1 }, fixture.name)
                } else {
                    refused += 1
                    XCTAssertEqual(values, fixture.card.initialValues, fixture.name)
                }
            }
        }
        XCTAssertGreaterThan(taken, 10)
        XCTAssertGreaterThan(refused, 1)
    }

    func testAnInputTakesOnlyWhatTheCardOffers() {
        let slider = CardNode.slider(.init(name: "a", label: "a", min: 10, max: 95, step: 20, value: 10))
        XCTAssertTrue(slider.accepts(.level(90)))
        for level in [9, 11, 95, 110] { XCTAssertFalse(slider.accepts(.level(level)), "\(level)") }
        XCTAssertFalse(slider.accepts(.tick(true)))
        if case .slider(let slider) = slider {
            XCTAssertEqual([-5, 19, 21, 94, 1_000].map(slider.nearest), [10, 10, 30, 90, 90])
        }
        let choice = CardNode.choice(.init(name: "a", label: "a", options: [.init(value: "caf\u{E9}", label: "a")]))
        XCTAssertTrue(choice.accepts(.text("caf\u{E9}")))
        XCTAssertFalse(choice.accepts(.text("cafe\u{301}")))
        let field = CardNode.field(.init(name: "a", label: "a"))
        for text in ["a\nb", "a\r\nb", "a\tb", "a\u{2028}b", String(repeating: "a", count: 2_001)] {
            XCTAssertFalse(field.accepts(.text(text)))
            XCTAssertTrue(field.accepts(.text(CardNode.Field.text(from: text))))
        }
        // One character to Swift, and two to the daemon.
        XCTAssertFalse(field.accepts(.text(String(repeating: "e\u{301}", count: 1_001))))
        XCTAssertTrue(field.accepts(.text(String(repeating: "e\u{301}", count: 1_000))))
    }

    @MainActor
    func testWhatTheDaemonChangesWinsAndAnUnchangedCardTakesNothingBack() throws {
        func card(_ checked: Bool, level: Int = 1, isActive: Bool = true) -> Card {
            Card(view: ["title": "t", "state": isActive ? "active" : "done", "children": [
                ["type": "toggle", "name": "on", "label": "On", "checked": .bool(checked)],
                ["type": "slider", "name": "level", "label": "Level", "min": 0, "max": 9, "step": 1, "value": .int(Int64(level))],
            ]])!
        }
        let input = CardInput()
        let first = card(false)
        input.set(.tick(true), of: first.children[0], in: first)
        input.set(.level(7), of: first.children[1], in: first)
        input.setOpen("a", true)
        XCTAssertEqual(input.values(in: first), ["on": .tick(true), "level": .level(7)])
        input.cardChanged(to: card(false))
        XCTAssertEqual(input.values(in: first), ["on": .tick(true), "level": .level(7)])
        // The daemon sets the level, and later back.
        input.cardChanged(to: card(false, level: 4))
        XCTAssertEqual(input.values(in: card(false, level: 4)), ["on": .tick(true), "level": .level(4)])
        XCTAssertEqual(input.values(in: first), ["on": .tick(true), "level": .level(1)])
        // Back to what the card holds is no change.
        input.set(.tick(false), of: first.children[0], in: first)
        XCTAssertEqual(input.values(in: card(true)), ["on": .tick(true), "level": .level(1)])
        input.set(.tick(true), of: first.children[0], in: first)
        XCTAssertEqual(input.values(in: card(false, isActive: false)), ["on": .tick(false), "level": .level(1)])
        XCTAssertTrue(input.isOpen("a", atFirst: false))
    }

    @MainActor
    func testAnInputThatIsAboutSomethingElseIsNew() {
        func card(_ title: String, section: String = "Replies", note: String = "Late") -> Card {
            Card(view: ["title": "t", "state": "active", "children": [
                ["type": "section", "title": .string(section), "children": [
                    ["type": "item", "title": .string(title), "name": "nudge.0", "checked": true, "children": [
                        ["type": "text", "text": .string(note)],
                    ]],
                    ["type": "slider", "name": "level", "label": "Level", "min": 0, "max": 9, "step": 1, "value": 1],
                ]],
            ]])!
        }
        let first = card("Noor")
        func ticked(after next: Card) -> [String: InputValue] {
            let input = CardInput()
            input.set(.tick(false), of: control("nudge.0", in: first)!, in: first)
            input.set(.level(5), of: control("level", in: first)!, in: first)
            input.cardChanged(to: next)
            return input.values(in: next)
        }
        XCTAssertEqual(ticked(after: first), ["nudge.0": .tick(false), "level": .level(5)])
        for next in [card("Ilse"), card("Noor", note: "Early")] {
            XCTAssertEqual(ticked(after: next), ["nudge.0": .tick(true), "level": .level(5)])
        }
        XCTAssertEqual(ticked(after: card("Noor", section: "Tasks")), ["nudge.0": .tick(true), "level": .level(1)])
    }

    func testWhatIsOutsideOfAControlIsBroughtIn() {
        func slider(_ value: Int, step: Int = 5) -> CardNode {
            .slider(.init(name: "a", label: "a", min: 10, max: 95, step: step, value: value))
        }
        XCTAssertEqual([-3, 10, 42, 400].map { slider($0).initialValue }, [10, 10, 40, 95].map(InputValue.level))
        XCTAssertEqual(slider(95, step: 20).initialValue, .level(90))
        let options = [CardNode.Option(value: "a", label: "A")]
        XCTAssertNil(CardNode.choice(.init(name: "a", label: "a", value: "b", options: options)).initialValue)
        XCTAssertEqual(CardNode.choice(.init(name: "a", label: "a", value: "a", options: options)).initialValue, .text("a"))
    }

    @MainActor
    func testInputsStayWhenATurnGetsItsID() {
        let inputs = CardInputs()
        let input = inputs.input(of: CardKey(turn: .local("a"), card: "lights"))
        inputs.move(from: .local("a"), to: .id(7))
        XCTAssertTrue(inputs.input(of: CardKey(turn: .id(7), card: "lights")) === input)
        XCTAssertFalse(inputs.input(of: CardKey(turn: .local("a"), card: "lights")) === input)
    }

    // MARK: Actions

    func testAPressNamesTheControlAndTheVersionOfTheCard() throws {
        let widget = WidgetSpec(id: "day_plan", kind: "day_plan", title: "Today", rev: "9f2c4e0a11d37b58")
        let request = CardRequest(
            control: "confirm", action: .host(id: "plan.confirm", sends: true),
            values: ["task.0": .tick(true), "level": .level(4), "note": .text("a")],
            rev: "9f2c4e0a11d37b58"
        )
        var press = try XCTUnwrap(CardPress(request, on: widget, turn: 7))
        XCTAssertNotEqual(press.actionID, CardPress(request, on: widget, turn: 7)?.actionID)
        XCTAssertNotNil(press.actionID.wholeMatch(of: /[A-Za-z0-9_-]{8,64}/))
        press.actionID = "6f1c0e1e-7f0b"
        XCTAssertEqual(press.fields, [
            "turnId": .uint(7), "widgetId": "day_plan", "rev": "9f2c4e0a11d37b58", "control": "confirm",
            "values": ["task.0": true, "level": 4, "note": "a"], "actionId": "6f1c0e1e-7f0b",
        ])
        for action in [CardAction.prompt("a"), .compose("a", hint: nil), .url("https://example.org"), .unknown] {
            XCTAssertNil(CardPress(CardRequest(control: "a", action: action, values: [:], rev: "r"), on: widget, turn: 7))
        }
        // A daemon that sends no `rev` cannot carry anything out.
        XCTAssertNil(CardPress(CardRequest(control: "a", action: request.action, values: [:]), on: widget, turn: 7))
    }

    func testAReplyIsReadAsWhatItMeansForTheReader() {
        let copy = SharedCopy.fallback.card
        let done = CardReply(["actionId": "a", "outcome": "done", "message": "", "widgets": [
            ["turn_id": 7, "widget": ["id": "a", "kind": "tasks", "title": "Tasks", "data": [:], "rev": "b"]],
            ["turn_id": 7],
        ]])
        XCTAssertEqual(done.result(copy), .accepted)
        XCTAssertEqual(done.replacements.map(\.turnID), [7])
        XCTAssertEqual(done.replacements.first?.widget.rev, "b")
        XCTAssertEqual(CardReply(["outcome": "started", "streamId": 3]).result(copy), .accepted)
        XCTAssertTrue(done.isSettled)
        XCTAssertFalse(CardReply(["outcome": "refused", "settled": false]).isSettled)
        XCTAssertFalse(CardReply(nil).isSettled)
        XCTAssertEqual(CardReply(["outcome": "refused", "message": "Changed."]).result(copy), .refused("Changed."))
        for data in [["outcome": "later"], [:], nil] as [AnyCodable?] {
            XCTAssertEqual(CardReply(data).result(copy), .refused("Problem"))
        }
    }

    // MARK: Access

    func testWhatCanBeUsed() {
        let all = CardAbilities(hasDaemonActions: true)
        let answering = CardAbilities(isAnswering: true, hasDaemonActions: true)
        let prompt = CardAction.prompt("a"), set = CardAction.host(id: "a", sends: false)
        let confirm = CardAction.host(id: "a", sends: true), link = CardAction.url("https://example.org")
        for action in [prompt, .submit("a"), confirm] {
            XCTAssertEqual(CardAccess(action, .live, all), .ready)
            XCTAssertEqual(CardAccess(action, .live, answering), .disabled)
        }
        for action in [set, link, .compose("a", hint: nil)] {
            XCTAssertEqual(CardAccess(action, .live, answering), .ready)
        }
        let early = CardAbilities(hasTurnID: false, hasDaemonActions: true)
        for action in [set, .submit("a")] {
            XCTAssertEqual(CardAccess(action, .live, early), .disabled)
            XCTAssertEqual(CardAccess(action, .live, CardAbilities()), .disabled)
        }
        XCTAssertEqual(CardAccess(prompt, .live, early), .ready)
        XCTAssertEqual(CardAccess(prompt, .superseded, all), .hidden)
        XCTAssertEqual(CardAccess(link, .superseded, all), .ready)
        XCTAssertEqual(CardAccess(nil, .live, all), .disabled)
        XCTAssertEqual(CardAccess(nil, .done, all), .hidden)
        XCTAssertEqual(CardAccess(.unknown, .live, all), .disabled)
        for url in ["http://example.org", "file:///etc/passwd", "javascript:alert(1)", "https:", ""] {
            XCTAssertEqual(CardAccess(.url(url), .live, all), .disabled, url)
        }

        let field = CardNode.field(.init(name: "a", label: "a", action: confirm))
        XCTAssertTrue(CardAccess.canChange(field, .live, answering))
        XCTAssertFalse(CardAccess.canChange(field, .live, CardAbilities()))
        XCTAssertFalse(CardAccess.canChange(field, .done, all))
        let tick = CardNode.item(.init(title: "a", name: "a", checked: true))
        XCTAssertTrue(CardAccess.canChange(tick, .live, answering))
        XCTAssertFalse(CardAccess.canChange(tick, .superseded, all))
    }

    /// The title of a change says little, the change itself is what is approved.
    @MainActor
    func testATickOnAnotherChangeIsForgotten() throws {
        func card(_ line: String) throws -> Card {
            try XCTUnwrap(Card(view: [
                "title": "a", "state": "active", "children": [["type": "item", "title": "People", "name": "hunk.0", "checked": false, "children": [
                    ["type": "diff", "lines": [["op": "add", "runs": [["text": .string(line)]]]]],
                ]]],
            ]))
        }
        let input = CardInput()
        let first = try card("Noor likes tea.")
        input.set(.tick(true), of: first.children[0], in: first)
        input.cardChanged(to: try card("Noor likes tea."))
        XCTAssertEqual(input.values(in: first)["hunk.0"], .tick(true))
        let second = try card("Noor has moved.")
        XCTAssertNotEqual(first.children, second.children)
        input.cardChanged(to: second)
        XCTAssertEqual(input.values(in: second)["hunk.0"], .tick(false))
    }

    func testTheSamePressKeepsItsIDUntilItIsSettled() throws {
        let widget = WidgetSpec(id: "w", kind: "a", title: "a", rev: "r")
        func press(_ control: String = "on", _ isOn: Bool = true) throws -> CardPress {
            let request = CardRequest(control: control, action: .host(id: "a", sends: false), values: [control: .tick(isOn)], rev: "r")
            return try XCTUnwrap(CardPress(request, on: widget, turn: 7))
        }
        var presses = CardPresses()
        func send(_ press: CardPress) -> CardPress {
            var press = press
            presses.identify(&press)
            return press
        }
        let first = send(try press())
        XCTAssertEqual(send(try press()).actionID, first.actionID)
        XCTAssertNotEqual(send(try press("off")).actionID, first.actionID)
        XCTAssertEqual(send(try press()).actionID, first.actionID)
        presses.settle(first)
        let second = send(try press())
        XCTAssertNotEqual(second.actionID, first.actionID)
        // Switched off meanwhile, so switching on is something new.
        _ = send(try press("on", false))
        XCTAssertNotEqual(send(try press()).actionID, second.actionID)
    }

    // MARK: Segments

    func testAnAnswerIsReadInItsOrder() throws {
        let parts = try XCTUnwrap(try json("crates/hc-markdown/tests/parts.json")["segments"]?.arrayValue)
        var raw = parts.map { part -> AnyCodable in
            .object(part.objectValue!.merging(["type": "markdown"]) { $1 })
        }
        raw.insert(["type": "card", "id": "c:a", "widgetId": "a"], at: 1)
        raw.insert(["type": "video", "id": "v"], at: 2)
        raw.append(["type": "card", "id": "c:a", "widgetId": "a"])
        raw.append(["type": "card", "id": "c:gone", "widgetId": "gone"])
        let read = try XCTUnwrap(AnswerSegment.list(.array(raw), widgets: ["a", "b"]))
        XCTAssertEqual(read.count, parts.count + 2)
        XCTAssertEqual(read[1], .card(id: "c:a", widgetID: "a"))
        XCTAssertEqual(read.last, .card(id: "c:b", widgetID: "b"))
        for (segment, part) in zip([read[0]] + read[2...], parts) {
            guard case .markdown(let markdown) = segment else { return XCTFail() }
            XCTAssertEqual(markdown.html, part["html"]?.stringValue)
            XCTAssertEqual(markdown.text, part["text"]?.stringValue)
            XCTAssertEqual(markdown.isFirst, part["first"]?.boolValue)
            XCTAssertEqual(markdown.after, part["after"]?.stringValue)
            XCTAssertEqual(markdown.headings.map(\.text), part["headings"]?.arrayValue?.compactMap { $0["text"]?.stringValue })
        }
        XCTAssertNil(AnswerSegment.list(nil, widgets: ["a"]))
        XCTAssertEqual(AnswerSegment.list([], widgets: []), [])
    }

    func testWhatIsDoneStaysDoneAfterANewerCard() {
        XCTAssertEqual(CardStanding(isActive: true, isSuperseded: false), .live)
        XCTAssertEqual(CardStanding(isActive: true, isSuperseded: true), .superseded)
        XCTAssertEqual(CardStanding(isActive: false, isSuperseded: true), .done)
        XCTAssertEqual(CardStanding(isActive: false, isSuperseded: false), .done)
    }
}
