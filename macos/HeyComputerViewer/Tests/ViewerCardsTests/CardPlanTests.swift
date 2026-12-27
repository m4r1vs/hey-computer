import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerShared
import XCTest

final class CardPlanTests: XCTestCase {
    private func card(_ children: AnyCodable...) -> Card {
        Card(view: ["title": "t", "state": "active", "children": .array(children)])!
    }

    private func button(_ name: String, tone: AnyCodable = "neutral") -> AnyCodable {
        ["type": "button", "name": .string(name), "label": "a", "tone": tone, "action": ["type": "prompt", "text": "a"]]
    }

    func testOneButtonHasTheMostWeight() {
        let inRow: AnyCodable = ["type": "item", "title": "a", "children": [button("row", tone: "accent")]]
        XCTAssertNil(CardPlan(card(inRow, button("b"))).prominent)
        let section: AnyCodable = ["type": "section", "title": "s", "children": [button("c", tone: "accent")]]
        XCTAssertEqual(CardPlan(card(inRow, section, button("d", tone: "accent"))).prominent, "c")
        XCTAssertNil(CardPlan(card(["type": "button", "name": "a", "label": "a", "tone": "accent"])).prominent)
    }

    func testBadgesAndButtonsOfARowHaveTheirPlaces() {
        let plan = CardPlan(card(["type": "item", "title": "a", "children": [
            ["type": "row", "children": [["type": "badge", "text": "one"], button("x")]],
            ["type": "text", "text": "words"],
            ["type": "badge", "text": "two"],
        ]]))
        guard case .rows(let rows)? = plan.blocks.first, case .entry(_, let facts, let body, let buttons)? = rows.first else {
            return XCTFail()
        }
        XCTAssertEqual(facts.map(\.text), ["one", "two"])
        XCTAssertEqual(buttons.map(\.name), ["x"])
        XCTAssertEqual(body, [.single(.text("words", role: .body, tone: .neutral))])
    }

    func testTheOnlySwitchOfAPartIsInItsHeading() {
        let on: AnyCodable = ["type": "toggle", "name": "on", "label": "On"]
        let other: AnyCodable = ["type": "toggle", "name": "other", "label": "Other"]
        guard case .part(_, _, let toggle, let blocks)? = CardPlan(card(
            ["type": "section", "title": "Hall", "children": [on, ["type": "count", "of": "on", "label": "on"]]],
            button("x")
        )).blocks.first else { return XCTFail() }
        XCTAssertEqual(toggle?.name, "on")
        XCTAssertEqual(blocks, [])
        for children in [["type": "section", "children": [on]], ["type": "section", "title": "a", "children": [on, other]]] as [AnyCodable] {
            guard case .part(_, _, let toggle, let blocks)? = CardPlan(card(children, button("x"))).blocks.first else { return XCTFail() }
            XCTAssertNil(toggle)
            XCTAssertEqual(blocks.count, 1)
        }
    }

    func testOneThingWithANameIsTheHeadline() {
        let section: AnyCodable = ["type": "section", "title": "Album", "children": [
            ["type": "text", "role": "note", "text": "Artist"], ["type": "text", "text": "Words"],
        ]]
        let cover: AnyCodable = ["type": "image", "url": "https://example.org/a", "alt": "a"]
        for children in [[cover, section], [section]] {
            let plan = CardPlan(Card(view: ["title": "t", "children": .array(children)])!)
            XCTAssertEqual(plan.headline?.title, "Album")
            XCTAssertEqual(plan.headline?.note, "Artist")
            XCTAssertEqual(plan.headline?.image != nil, children.count == 2)
            XCTAssertEqual(plan.blocks, [.single(.text("Words", role: .body, tone: .neutral))])
        }
        XCTAssertNil(CardPlan(card(section, section)).headline)
        XCTAssertNil(CardPlan(card(["type": "section", "title": "a", "children": [["type": "list", "children": []]]])).headline)
        XCTAssertNil(CardPlan(card(cover)).headline)
    }

    func testOnlyAnItemThatIsInNoListIsHighlighted() {
        let item: AnyCodable = ["type": "item", "title": "a", "tone": "accent", "children": [["type": "text", "text": "b"]]]
        guard case .highlight(let shown, let blocks)? = CardPlan(card(item)).blocks.first else { return XCTFail() }
        XCTAssertEqual(shown.title, "a")
        XCTAssertEqual(blocks.count, 1)
        guard case .rows? = CardPlan(card(["type": "list", "children": [item]])).blocks.first else { return XCTFail() }
    }

    func testFoldsKeepTheirNames() {
        func keys(_ card: Card) -> [String] {
            CardPlan(card).blocks.flatMap { block -> [CardRow] in if case .rows(let rows) = block { rows } else { [] } }
                .compactMap { if case .fold(let key, _, _, _) = $0 { key } else { nil } }
        }
        let fold: AnyCodable = ["type": "disclosure", "title": "Stops", "children": []]
        XCTAssertEqual(keys(card(fold, fold)), ["Stops", "Stops#1"])
        XCTAssertEqual(keys(card(["type": "text", "text": "New"], fold)), ["Stops"])
    }

    func testEverySymbolExists() {
        for symbol in Icon.allCases.map(\.symbol) + Tone.allCases.compactMap(\.symbol) {
            XCTAssertNotNil(NSImage(systemSymbolName: symbol, accessibilityDescription: nil), symbol)
        }
    }

    /// Everything that a card says has a place.
    func testNothingOfAPlanIsLost() throws {
        let folder = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../tests/fixtures/widgets").standardizedFileURL
        for group in ["expand", "authored", "tolerant"] {
            let files = try FileManager.default.contentsOfDirectory(
                at: folder.appendingPathComponent(group), includingPropertiesForKeys: nil
            )
            for file in files where file.pathExtension == "json" {
                let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
                let card = try XCTUnwrap(Card(view: raw["view"]))
                var nodes: [CardNode] = []
                card.walk { node in
                    switch node {
                    case .section, .row, .grid, .list, .option, .unknown, .disclosure: break
                    case .item(var item):
                        item.children = []
                        nodes.append(.item(item))
                    default: nodes.append(node)
                    }
                }
                let plan = CardPlan(card)
                let headline: [CardNode] = plan.headline.map { headline in
                    // The square is what a tall one is drawn as here.
                    (headline.image.map { [.image(url: $0.url, alt: $0.alt, aspect: .square)] } ?? [])
                        + (headline.note.map { [.text($0, role: .note, tone: .neutral)] } ?? [])
                } ?? []
                let placed = headline + (plan.count.map { [.count($0)] } ?? []) + placed(plan.blocks)
                XCTAssertEqual(placed.map { "\($0)" }.sorted(), nodes.map { "\($0)" }.sorted(), file.lastPathComponent)
            }
        }
    }

    private func placed(_ blocks: [CardBlock]) -> [CardNode] {
        blocks.flatMap { block -> [CardNode] in
            switch block {
            case .part(_, let count, let toggle, let blocks):
                (count.map { [.count($0)] } ?? []) + (toggle.map { [.toggle($0)] } ?? []) + placed(blocks)
            case .rows(let rows):
                rows.flatMap { row -> [CardNode] in
                    switch row {
                    case .entry(var item, let facts, let body, let buttons):
                        { item.children = []; return [.item(item)] }()
                            + facts.map(CardNode.badge) + placed(body) + buttons.map(CardNode.button)
                    case .input(let node): [node]
                    case .fold(_, _, _, let blocks): placed(blocks)
                    }
                }
            case .cells(let cells): cells.flatMap(placed)
            case .highlight(let item, let blocks): [.item(item)] + placed(blocks)
            case .facts(let badges): badges.map(CardNode.badge)
            case .buttons(let buttons): buttons.map(CardNode.button)
            case .single(let node): [node]
            }
        }
    }
}
