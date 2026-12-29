import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

@MainActor
final class CardSegmentTests: XCTestCase {
    private var context: CardContext!
    private var calls: [String] = []

    override func setUp() async throws {
        calls = []
        context = CardContext(copy: SharedCopy.fallback.card, code: CodeColors(), accent: .blue)
        context.send = { [self] in calls.append("send \($0)") }
        context.compose = { [self] in calls.append("compose \($0) \($1 ?? "-")") }
        context.open = { [self] in calls.append("open \($0)") }
        context.apply = { [self] in calls.append("apply \($0.replacements.map(\.turnID))") }
        context.started = { [self] in calls.append("started \($0["streamId"]?.uint64Value ?? 0)") }
        context.command = { [self] name, fields in
            calls.append("\(name) \(fields["control"]?.stringValue ?? "")")
            return ["outcome": "done"]
        }
    }

    private func widget(_ id: String, group: String? = nil, rev: String? = "r") -> WidgetSpec {
        WidgetSpec(id: id, kind: "a", title: "a", view: [
            "title": "a", "state": "active", "group": group.map(AnyCodable.string) ?? .null,
            "children": [["type": "text", "text": "words"]],
        ], rev: rev)
    }

    private func state(_ turns: [[WidgetSpec]]) -> (ConversationState, [ConversationTurn]) {
        let turns = turns.enumerated().map { index, widgets in
            ConversationTurn(key: index, turn: ViewerTurn(id: "\(index)", turnId: UInt64(index + 1), widgets: widgets))
        }
        var state = ConversationState()
        state.items = turns.map(ConversationItem.turn)
        return (state, turns)
    }

    func testOnlyTheLastCardOfAGroupIsNotSuperseded() {
        let (state, turns) = state([
            [widget("a", group: "plan"), widget("b", group: "lights"), widget("c")],
            [widget("a", group: "plan"), widget("d", group: "plan")],
            [widget("c")],
        ])
        func isSuperseded(_ turn: Int, _ index: Int) -> Bool {
            CardSegment.isSuperseded(turns[turn].turn.widgets[index], in: turns[turn], of: state)
        }
        XCTAssertTrue(isSuperseded(0, 0))
        XCTAssertFalse(isSuperseded(0, 1))
        XCTAssertFalse(isSuperseded(0, 2))
        XCTAssertTrue(isSuperseded(1, 0))
        XCTAssertFalse(isSuperseded(1, 1))
    }

    /// It is asked for by the turn, and only once there is one that the daemon knows.
    func testAPhotoOfTheDaemonIsAskedForByTheCard() async throws {
        var asked: [[String: AnyCodable]] = []
        context.command = { name, fields in
            XCTAssertEqual(name, "card_picture")
            asked.append(fields)
            return ["outcome": "missing"]
        }
        func recipe(rev: String?) -> WidgetSpec {
            WidgetSpec(id: "a soup", kind: "recipe", title: "a", view: [
                "title": "a", "state": "active", "children": [["type": "cover", "stored": true, "title": "Pumpkin soup", "alt": "Pumpkin soup"]],
            ], rev: rev)
        }
        let window = NSWindow(contentRect: NSRect(x: -30_000, y: -30_000, width: 720, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        for (rev, turn) in [(nil, 7), ("r", nil), ("r", 7)] as [(String?, UInt64?)] {
            let segment = CardSegment(key: CardKey(turn: .local("a"), card: "a soup"), context: context)
            segment.frame = NSRect(x: 0, y: 0, width: 720, height: 600)
            window.contentView?.addSubview(segment)
            let shown = ConversationTurn(key: 0, turn: ViewerTurn(id: "0", turnId: turn, widgets: [recipe(rev: rev)]))
            segment.show(recipe(rev: rev), in: shown, of: ConversationState(), isAnswering: false)
            for _ in 0..<100 where asked.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
            XCTAssertEqual(asked.isEmpty, rev == nil || turn == nil)
        }
        XCTAssertEqual(asked, [["turnId": .uint(7), "widgetId": "a soup", "rev": "r"]])
        // Another card's photo, by an address that a tree has made up.
        let other = try XCTUnwrap(URL(string: "stored:/8/r/a%20soup"))
        let image = await context.stored(other, of: recipe(rev: "r"), turn: 7)
        XCTAssertNil(image)
        XCTAssertEqual(asked.count, 1)
    }

    func testEachActionGoesWhereItBelongs() async {
        func perform(_ action: CardAction, _ widget: WidgetSpec, turn: UInt64? = 7) async -> CardOutcome {
            await context.perform(CardRequest(control: "x", action: action, values: [:], rev: widget.rev), on: widget, turn: turn)
        }
        let card = widget("a")
        let host = CardAction.host(id: "plan.confirm", sends: true)
        for action in [.prompt("hi"), .compose("hi", hint: "h"), .url("https://example.org/a"), host] as [CardAction] {
            let outcome = await perform(action, card)
            XCTAssertEqual(outcome, .accepted)
        }
        XCTAssertEqual(calls, ["send hi", "compose hi h", "open https://example.org/a", "card_action x"])

        calls = []
        for outcome in [
            await perform(.url("file:///etc/passwd"), card), await perform(.unknown, card),
            await perform(host, card, turn: nil), await perform(host, widget("a", rev: nil)),
        ] {
            XCTAssertEqual(outcome, .refused("Problem"))
        }
        XCTAssertEqual(calls, [])

        context.command = { _, _ in
            ["outcome": "started", "streamId": 3, "widgets": [["turn_id": 7, "widget": ["id": "a", "kind": "a"]]]]
        }
        var outcome = await perform(host, card)
        XCTAssertEqual(outcome, .accepted)
        XCTAssertEqual(calls, ["apply [7]", "started 3"])
        context.command = { _, _ in ["outcome": "refused", "message": "This card has changed."] }
        outcome = await perform(host, card)
        XCTAssertEqual(outcome, .refused("This card has changed."))
        struct Broken: LocalizedError { var errorDescription: String? { "No connection." } }
        context.command = { _, _ in throw Broken() }
        outcome = await perform(host, card)
        XCTAssertEqual(outcome, .refused("No connection."))
    }

    /// `nudge.0` was somebody else then.
    func testAPressIsOnTheCardThatWasSeen() async throws {
        func nudge(_ name: String, rev: String) -> WidgetSpec {
            WidgetSpec(id: "a", kind: "a", title: "a", view: ["title": "a", "state": "active", "children": [
                ["type": "button", "name": "nudge.0", "label": .string(name), "action": ["type": "host", "id": "plan.draft", "sends": true]],
            ]], rev: rev)
        }
        var sent: [String: AnyCodable]?
        context.command = { _, fields in
            sent = fields
            return ["outcome": "refused", "settled": true, "message": "This card has changed."]
        }
        let (state, turns) = state([[nudge("Noor", rev: "1")]])
        let key = CardKey(turn: .id(1), card: "a")
        let segment = CardSegment(key: key, context: context)
        segment.show(nudge("Noor", rev: "1"), in: turns[0], of: state, isAnswering: false)
        let seen = try XCTUnwrap(segment.host.model.card)
        let input = context.inputs.input(of: key)
        input.run(seen.children[0], in: seen, copy: context.copy, perform: segment.host.root.perform)
        segment.show(nudge("Ilse", rev: "2"), in: turns[0], of: state, isAnswering: false)
        for _ in 0..<200 where !input.running.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(sent?["rev"], "1")
        XCTAssertEqual(sent?["control"], "nudge.0")
        XCTAssertEqual(segment.host.model.card?.rev, "2")
        XCTAssertEqual(input.problem, "This card has changed.")
    }

    func testWhatWasDoneBeforeTheTurnHadItsIDStays() throws {
        let card = WidgetSpec(id: "a", kind: "a", title: "a", view: ["title": "a", "state": "active", "children": [
            ["type": "item", "title": "Tea", "name": "tea", "checked": true],
        ]], rev: "r")
        var (state, turns) = state([[card]])
        turns[0].turn.turnId = nil
        let segment = CardSegment(key: CardKey(turn: .local("stream-3"), card: "a"), context: context)
        segment.show(card, in: turns[0], of: state, isAnswering: true)
        XCTAssertFalse(segment.host.model.abilities.hasTurnID)
        let shown = try XCTUnwrap(segment.host.model.card)
        let input = segment.host.root.input
        input.set(.tick(false), of: shown.children[0], in: shown)

        context.inputs.move(from: .local("stream-3"), to: .id(1))
        turns[0].turn.turnId = 1
        state.items = [.turn(turns[0])]
        segment.show(card, in: turns[0], of: state, isAnswering: true)
        XCTAssertTrue(segment.host.model.abilities.hasTurnID)
        XCTAssertTrue(context.inputs.input(of: CardKey(turn: .id(1), card: "a")) === input)
        XCTAssertEqual(input.values(in: shown), ["tea": .tick(false)])
    }

    func testAPressIsSentAgainWithItsIDUntilThereIsAnAnswer() async {
        struct Broken: Error {}
        var ids: [String?] = []
        var replies: [AnyCodable?] = [
            nil, ["outcome": "refused", "settled": false], ["outcome": "started", "settled": true], ["outcome": "done", "settled": true],
        ]
        context.command = { _, fields in
            ids.append(fields["actionId"]?.stringValue)
            guard let reply = replies.removeFirst() else { throw Broken() }
            return reply
        }
        for _ in 0..<4 {
            let request = CardRequest(control: "x", action: .host(id: "plan.confirm", sends: true), values: ["a": .tick(true)], rev: "r")
            _ = await context.perform(request, on: widget("a"), turn: 7)
        }
        XCTAssertEqual(Set(ids.prefix(3)).count, 1)
        XCTAssertNotNil(ids[0])
        XCTAssertNotEqual(ids[3], ids[0])
    }

    /// From an older server, or of a kind that is gone. It is not hidden.
    func testACardWithoutATreeSaysSo() {
        let old = WidgetSpec(id: "a", kind: "custom_html", title: "A map")
        let (state, turns) = state([[old]])
        let segment = CardSegment(key: CardKey(turn: .id(1), card: "a"), context: context)
        segment.show(old, in: turns[0], of: state, isAnswering: false)
        XCTAssertEqual(segment.host.model.card?.title, "A map")
        XCTAssertEqual(segment.host.model.card?.children, [.text(SharedCopy.fallback.card.unavailable, role: .note, tone: .neutral)])
        XCTAssertGreaterThan(segment.height(forWidth: 720), 40)
        // The daemon is a new one after a while.
        segment.show(widget("a"), in: turns[0], of: state, isAnswering: false)
        XCTAssertNotEqual(segment.host.model.card?.title, "A map")
        var nameless = old
        nameless.title = ""
        segment.show(nameless, in: turns[0], of: state, isAnswering: false)
        XCTAssertEqual(segment.host.model.card?.title, SharedCopy.fallback.card.unavailable)
        XCTAssertEqual(segment.host.model.card?.children, [])
    }
}
