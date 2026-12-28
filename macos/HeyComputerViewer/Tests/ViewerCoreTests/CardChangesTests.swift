@testable import ViewerShared
import XCTest

/// What goes along with a message that is written by hand. The same as `src/viewer/card_tests.js`
/// says of Linux.
@MainActor
final class CardChangesTests: XCTestCase {
    private let inputs = CardInputs()
    private let copy = SharedCopy.fallback.card
    private var shown: [(key: CardKey, widget: WidgetSpec)] = []

    // MARK: Helpers

    private static func item(_ name: String, _ title: String, _ checked: Bool) -> AnyCodable {
        ["type": "item", "name": .string(name), "title": .string(title), "checked": .bool(checked)]
    }

    private static func plan(_ id: String = "plan", bread: Bool = false, walk: String = "Walk", state: String = "active") -> WidgetSpec {
        widget(id, [item("a", "Bake bread", bread), item("b", walk, true)], state: state)
    }

    private static func widget(_ id: String, _ children: [AnyCodable], state: String = "active") -> WidgetSpec {
        WidgetSpec(id: id, kind: "a", title: "t", view: ["title": "t", "state": .string(state), "children": .array(children)], rev: "r")
    }

    private func key(_ id: String) -> CardKey { CardKey(turn: .id(1), card: id) }

    /// The oldest first, as in a conversation.
    private func show(_ widgets: WidgetSpec...) {
        shown = widgets.reversed().map { (key($0.id), $0) }
        inputs.show(shown)
    }

    private func set(_ name: String, _ value: InputValue, on id: String = "plan", line: UInt = #line) throws {
        let card = try XCTUnwrap(shown.first { $0.widget.id == id }?.widget.card, line: line)
        var control: CardNode?
        card.walk { if $0.name == name { control = $0 } }
        inputs.input(of: key(id)).set(value, of: try XCTUnwrap(control, line: line), in: card)
    }

    private func run(_ action: CardAction, on id: String = "plan", outcome: CardOutcome = .accepted) async throws -> CardRequest {
        let card = try XCTUnwrap(shown.first { $0.widget.id == id }?.widget.card)
        let button = CardNode.button(.init(name: "go", label: "Go", action: action))
        var request: CardRequest?
        inputs.input(of: key(id)).run(button, in: card, copy: copy) {
            request = $0
            return outcome
        }
        while inputs.input(of: key(id)).running.contains("go") { await Task.yield() }
        return try XCTUnwrap(request)
    }

    // MARK: Tests

    func testAChangeGoesAlongOnce() throws {
        show(Self.plan())
        XCTAssertEqual(inputs.lines(beside: ""), [])
        XCTAssertEqual(inputs.tell(with: "Hello").lines, [])
        try set("a", .tick(true))
        try set("b", .tick(false))
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread", "✗ Walk"])
        XCTAssertEqual(inputs.tell(with: "Hello").lines, ["✓ Bake bread", "✗ Walk"])
        XCTAssertEqual(inputs.lines(beside: ""), [])
        XCTAssertEqual(inputs.tell(with: "And").lines, [])
        // Changed back, Computer has to know that too.
        try set("a", .tick(false))
        XCTAssertEqual(inputs.tell(with: "No").lines, ["✗ Bake bread"])
        XCTAssertEqual(inputs.lines(beside: ""), [])
    }

    func testAChangeThatIsTakenBackInTimeIsNone() throws {
        show(Self.plan())
        try set("a", .tick(true))
        try set("a", .tick(false))
        XCTAssertEqual(inputs.lines(beside: ""), [])
    }

    func testWhatIsLeftOutStaysSoUntilItIsChangedAgain() throws {
        show(Self.plan())
        try set("a", .tick(true))
        inputs.leave(beside: "")
        XCTAssertEqual(inputs.lines(beside: ""), [])
        XCTAssertEqual(inputs.tell(with: "Hello").lines, [])
        // The same again is no change.
        try set("a", .tick(true))
        XCTAssertEqual(inputs.lines(beside: ""), [])
        // Another one says nothing about it.
        try set("b", .tick(false))
        XCTAssertEqual(inputs.lines(beside: ""), ["✗ Walk"])
        try set("a", .tick(false))
        try set("a", .tick(true))
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread", "✗ Walk"])
    }

    func testWhatTheTextSaysIsNotSaidTwice() throws {
        show(Self.plan())
        try set("a", .tick(true))
        try set("b", .tick(false))
        for text in ["Fine\n\n✓ Bake bread", "  ✓ Bake bread  \r\nFine", "✓ Bake bread but not before noon"] {
            XCTAssertEqual(inputs.lines(beside: text), ["✗ Walk"], text)
        }
        for text in ["I said ✓ Bake bread", "✓ Bake breadsticks"] {
            XCTAssertEqual(inputs.lines(beside: text), ["✓ Bake bread", "✗ Walk"], text)
        }
        // It has been told when that is sent.
        XCTAssertEqual(inputs.tell(with: "✓ Bake bread\n✗ Walk").lines, [])
        XCTAssertEqual(inputs.lines(beside: ""), [])
    }

    func testWhatHasAnActionIsNoChange() async throws {
        let toggle: AnyCodable = [
            "type": "toggle", "name": "lamp", "label": "Lamp", "checked": false, "action": ["type": "host", "id": "x", "sends": false],
        ]
        show(Self.widget("plan", [Self.item("a", "Bake bread", false), toggle]))
        try set("lamp", .tick(true))
        XCTAssertEqual(inputs.lines(beside: ""), [])
        try set("a", .tick(true))
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread"])
        let request = try await run(.compose("Change it", hint: nil))
        XCTAssertEqual(request.action, .compose("Change it\n\nChanges on the card:\n✓ Bake bread", hint: nil))
    }

    func testEveryInputHasOneLine() throws {
        show(Self.widget("plan", [
            Self.item("a", "Bake\n  bread ", false),
            ["type": "toggle", "name": "t", "label": "Oven", "checked": true],
            ["type": "slider", "name": "s", "label": "Time", "min": 0, "max": 90, "step": 5, "value": 10, "unit": "min"],
            ["type": "choice", "name": "c", "label": "Flour", "children": [["type": "option", "value": "r", "label": "Rye"]]],
            ["type": "field", "name": "f", "label": "Note", "value": "salt"],
            ["type": "stepper", "name": "n", "label": "Loaves", "value": 1, "min": 1, "max": 2, "texts": ["1 loaf", "2 loaves"]],
        ]))
        for (name, value) in [("a", .tick(true)), ("t", .tick(false)), ("s", .level(45)), ("c", .text("r")), ("f", .text("no salt")), ("n", .level(2))] as [(String, InputValue)] {
            try set(name, value)
        }
        let lines = ["✓ Bake bread", "✗ Oven", "Time: 45 min", "Flour: Rye", "Note: no salt", "Loaves: 2 loaves"]
        XCTAssertEqual(inputs.lines(beside: ""), lines)
        XCTAssertEqual(inputs.lines(beside: lines.joined(separator: "\n")), [])
    }

    func testItIsAboutTheNewestCardThatHasSome() throws {
        show(Self.plan("old"), Self.plan("new"), Self.plan("untouched"))
        try set("a", .tick(true), on: "old")
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread"])
        try set("b", .tick(false), on: "new")
        XCTAssertEqual(inputs.lines(beside: ""), ["✗ Walk"])
        XCTAssertEqual(inputs.tell(with: "Hello").lines, ["✗ Walk"])
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread"])
        // What the text says of any card has been told.
        XCTAssertEqual(inputs.tell(with: "✓ Bake bread").lines, [])
        XCTAssertEqual(inputs.lines(beside: ""), [])
    }

    func testACardThatIsDoneOrGoneSaysNothing() throws {
        show(Self.plan())
        try set("a", .tick(true))
        show(Self.plan(state: "done"))
        XCTAssertEqual(inputs.lines(beside: ""), [])
        // Nor that it holds something else than what was told.
        show(Self.plan("told"))
        try set("a", .tick(true), on: "told")
        XCTAssertEqual(inputs.tell(with: "Hello").lines, ["✓ Bake bread"])
        show(Self.plan("told", state: "done"))
        XCTAssertEqual(inputs.lines(beside: ""), [])
        show(Self.plan("other"))
        try set("a", .tick(true), on: "other")
        show()
        XCTAssertEqual(inputs.lines(beside: ""), [])
        XCTAssertEqual(inputs.tell(with: "Hello").lines, [])
    }

    /// Also when no view has seen the card in between.
    func testWhatWasToldOfAnotherCardIsForgotten() throws {
        show(Self.plan())
        try set("a", .tick(true))
        try set("b", .tick(false))
        _ = inputs.tell(with: "Hello")
        // The same card again takes nothing back.
        show(Self.plan())
        XCTAssertEqual(inputs.lines(beside: ""), [])
        // The value of the one and the meaning of the other are new.
        show(Self.plan(bread: true, walk: "Run"))
        XCTAssertEqual(inputs.lines(beside: ""), [])
        show(Self.plan())
        XCTAssertEqual(inputs.lines(beside: ""), [])
        try set("a", .tick(true))
        try set("b", .tick(false))
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread", "✗ Walk"])
    }

    func testAMessageThatIsNotSentHasToldNothing() throws {
        show(Self.plan())
        try set("a", .tick(true))
        let first = inputs.tell(with: "✓ Bake bread")
        XCTAssertEqual(inputs.lines(beside: ""), [])
        inputs.takeBack(first.message)
        XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread"])

        // Two of them, of which only the second one or none arrives.
        for arrives in [true, false] {
            show(Self.plan("\(arrives)"))
            try set("a", .tick(true), on: "\(arrives)")
            let first = inputs.tell(with: "one")
            try set("a", .tick(false), on: "\(arrives)")
            let second = inputs.tell(with: "two")
            XCTAssertEqual([first.lines, second.lines], [["✓ Bake bread"], ["✗ Bake bread"]])
            inputs.takeBack(first.message)
            XCTAssertEqual(inputs.lines(beside: ""), [])
            if !arrives { inputs.takeBack(second.message) }
            XCTAssertEqual(inputs.lines(beside: ""), [])
            try set("a", .tick(true), on: "\(arrives)")
            XCTAssertEqual(inputs.lines(beside: ""), ["✓ Bake bread"])
        }
    }

    func testAButtonThatStartsATurnHasToldAll() async throws {
        for (action, outcome, isTold) in [
            (.host(id: "x", sends: true), .accepted, true), (.submit("Go"), .accepted, true),
            (.submit("Go"), .refused("no"), false), (.host(id: "x", sends: false), .accepted, false),
            // It says only its own text.
            (.prompt("Go"), .accepted, false),
        ] as [(CardAction, CardOutcome, Bool)] {
            let id = "\(action) \(outcome)"
            show(Self.plan(id))
            try set("a", .tick(true), on: id)
            _ = try await run(action, on: id, outcome: outcome)
            XCTAssertEqual(inputs.lines(beside: ""), isTold ? [] : ["✓ Bake bread"], id)
        }
    }

    func testAMessageAndItsChip() {
        XCTAssertEqual(copy.message("Hello", changes: []), "Hello")
        XCTAssertEqual(copy.message("Hello", changes: ["✓ a", "✗ b"]), "Hello\n\nChanges on the card:\n✓ a\n✗ b")
        XCTAssertEqual(copy.message("", changes: ["✓ a"]), "Changes on the card:\n✓ a")
        XCTAssertEqual([1, 2, 11].map(copy.changesChip), ["1 change on the card", "2 changes on the card", "11 changes on the card"])
    }
}
