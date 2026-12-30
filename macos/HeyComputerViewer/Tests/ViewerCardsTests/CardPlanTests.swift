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

    /// On every host a switch is a row with its label, also when it is the only one.
    func testInputsAreRowsOfOneGroup() {
        let on: AnyCodable = ["type": "toggle", "name": "on", "label": "On"]
        let note: AnyCodable = ["type": "field", "name": "note", "label": "Note"]
        for children in [[on], [on, note]] as [[AnyCodable]] {
            let section: AnyCodable = ["type": "section", "title": "Hall", "children": .array(children)]
            guard case .part(_, _, let blocks)? = CardPlan(card(section, button("x"))).blocks.first,
                  case .rows(let rows)? = blocks.first else { return XCTFail() }
            XCTAssertEqual(blocks.count, 1)
            XCTAssertEqual(rows.count, children.count)
        }
    }

    func testAWidePictureInFrontIsTheTopOfTheCard() {
        let image: AnyCodable = ["type": "image", "url": "https://example.org/a", "alt": "a", "aspect": "wide"]
        let text: AnyCodable = ["type": "text", "text": "b"]
        XCTAssertEqual(CardPlan(card(image, text)).hero?.url, "https://example.org/a")
        XCTAssertEqual(CardPlan(card(image, text)).blocks.count, 1)
        XCTAssertNil(CardPlan(card(text, image)).hero)
        XCTAssertEqual(CardPlan(card(text, image)).blocks.count, 2)
    }

    func testACoverIsTheTitleOnlyInFront() {
        let cover: AnyCodable = ["type": "cover", "title": "Rain"], count: AnyCodable = ["type": "count", "of": "a", "label": "b"]
        XCTAssertTrue(CardPlan(card(cover, count)).hasCover)
        XCTAssertEqual(CardPlan(card(cover, count)).blocks.count, 1, "a count has no title to stand beside")
        XCTAssertNil(CardPlan(card(cover, count)).count)
        XCTAssertFalse(CardPlan(card(count, cover)).hasCover)
        XCTAssertEqual(CardPlan(card(count, cover)).blocks.count, 1)
    }

    /// A value that is missing is no 0, and no line leads over it.
    func testWhatIsMissingIsAGap() throws {
        XCTAssertEqual(runs([nil, 1, 2, nil, 0, nil]), [1..<3, 4..<5])
        XCTAssertEqual(runs([Int?.none, nil]), [])
        func degrees(_ points: [(Int?, Int?)]) -> Degrees? {
            Degrees(CardNode.Course(points: points.map { CardNode.Point(label: "", low: $0, high: $1) }))
        }
        XCTAssertNil(degrees([(nil, nil)]))
        XCTAssertEqual(degrees([(nil, 20), (nil, nil), (nil, 10)]).map { [$0.least, $0.most] }, [10, 20])
        XCTAssertEqual(degrees([(nil, 20), (nil, nil)])?.isRange, false)
        XCTAssertEqual(degrees([(3, 20), (nil, 21)])?.isRange, true)
        // One degree is no great change.
        let still = try XCTUnwrap(degrees([(7, 8)]))
        XCTAssertLessThan(still.part(7) - still.part(8), 0.25)
    }

    /// From 2 degrees on there is a line to see.
    func testHoursThatAreAllTheSameAreOnlyNumbers() throws {
        func degrees(_ highs: [Int?], low: Int? = nil) throws -> Degrees {
            try XCTUnwrap(Degrees(CardNode.Course(points: highs.map { CardNode.Point(label: "", low: low, high: $0) })))
        }
        for calm in [[7, 7, 7], [7, 8, 7], [0, nil, -1], [7]] {
            XCTAssertTrue(try degrees(calm).isCalm, "\(calm)")
            XCTAssertEqual(try degrees(calm).height, Degrees.number)
        }
        XCTAssertFalse(try degrees([7, 8, 9]).isCalm)
        XCTAssertFalse(try degrees([1, nil, -1]).isCalm)
        XCTAssertFalse(try degrees([7, 7], low: 7).isCalm, "days have their groove")
    }

    /// As Rust scales them: 1000 is at least 10 mm in a day, and at least 4 mm in an hour.
    func testAFewDropsAreOnlyNumbers() {
        XCTAssertTrue(Band.isTooLittle([249, 30, nil], areSums: false))
        XCTAssertFalse(Band.isTooLittle([250, 0], areSums: false))
        XCTAssertTrue(Band.isTooLittle([99, 0], areSums: true))
        XCTAssertFalse(Band.isTooLittle([100], areSums: true))
        XCTAssertFalse(Band.isTooLittle([0, 0], areSums: true), "nothing is something else")
    }

    /// All hours have 7 degrees, and none has more than 0.3 mm.
    func testACalmEveningIsOnlyNumbers() throws {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../tests/fixtures/widgets/expand/weather_calm_evening.json").standardizedFileURL
        let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
        var courses: [CardNode.Course] = []
        try XCTUnwrap(Card(view: raw["view"])).walk { if case .course(let course) = $0 { courses.append(course) } }
        let course = try XCTUnwrap(courses.first)
        XCTAssertEqual(Degrees(course)?.isCalm, true)
        XCTAssertTrue(Band.isTooLittle(course.points.map(\.amount), areSums: false))
    }

    func testNoFigureIsAloneInItsLine() {
        for (count, fits, expected) in [
            (1, 1, 1), (2, 1, 1), (2, 3, 2), (3, 3, 3), (3, 2, 1), (4, 4, 4), (4, 3, 2), (5, 5, 3), (5, 3, 3), (5, 2, 1), (6, 6, 6), (6, 5, 3), (6, 2, 2),
        ] {
            XCTAssertEqual(FiguresLayout.perLine(count, fits: fits), expected, "\(count) with room for \(fits)")
        }
    }

    /// On a narrow card not every hour has its words, but the chosen one always does.
    func testTheMarkedHourHasItsWords() {
        for marked in 0..<12 {
            let columns = Columns(count: 12, width: 316, marked: marked)
            let shown = (0..<12).filter(columns.hasWords)
            XCTAssertTrue(shown.contains(marked))
            XCTAssertTrue(zip(shown, shown.dropFirst()).allSatisfy { $1 - $0 == columns.step }, "\(shown)")
        }
    }

    /// Else the symbols jump under the mouse, and a click into an empty place moves them.
    func testChoosingAnHourMovesNoOther() {
        for count in [7, 12, 18, 24] {
            for width in [300.0, 340, 520, 676] {
                for current in [nil, 0, 1, 5] {
                    let first = Columns(count: count, width: width, marked: current, current: current)
                    let shown = (0..<count).filter(first.hasWords)
                    for chosen in shown.map(Optional.some) + [nil] {
                        let columns = Columns(count: count, width: width, marked: chosen, current: current)
                        XCTAssertEqual((0..<count).filter(columns.hasWords), shown, "\(count) at \(width), \(String(describing: chosen))")
                    }
                    let places = shown.map(first.place)
                    XCTAssertTrue(zip(places, places.dropFirst()).allSatisfy { abs($0.upperBound - $1.lowerBound) < 0.01 }, "nothing is between them")
                    XCTAssertTrue(zip(shown, places).allSatisfy { $1.contains(first.x($0)) })
                    XCTAssertTrue(places.allSatisfy { $0.lowerBound >= 0 && $0.upperBound <= width })
                }
            }
        }
    }

    /// A day from 6 to 23, as a card of a window has it.
    func testAllHoursOfADayHaveTheirWords() throws {
        let points = (6..<24).map { #"{"label": "\#($0)", "high": 7}"# }.joined(separator: ",")
        let view = #"{"title": "a", "children": [{"type": "course", "points": [\#(points)]}]}"#
        let card = try XCTUnwrap(Card(view: JSONDecoder().decode(AnyCodable.self, from: Data(view.utf8))))
        guard case .course(let course)? = card.children.first else { return XCTFail("no course") }
        XCTAssertEqual(Columns(course, width: 676, marked: nil).step, 1)
        XCTAssertEqual(Columns(course, width: 340, marked: nil).step, 2)
    }

    func testNoTileIsLeftAlone() {
        for (count, most, expected) in [(1, 4, 1), (2, 4, 2), (3, 4, 3), (3, 2, 1), (4, 3, 2), (5, 4, 3), (7, 3, 1), (6, 4, 4)] {
            XCTAssertEqual(Tiles.perLine(count, most: most), expected, "\(count) with room for \(most)")
        }
    }

    /// The accent comes from the wallpaper and can be any color.
    @MainActor
    func testWordsInTheAccentCanBeRead() throws {
        // An olive, a dark red and a gray of wallpapers are among them.
        let wallpapers = [0x81913F, 0x6B1F1F, 0x808080].map { rgb in
            Color(red: Double(rgb >> 16) / 255, green: Double(rgb >> 8 & 255) / 255, blue: Double(rgb & 255) / 255)
        }
        for accent in [Color.yellow, .blue, .black, Color(red: 0.263, green: 0.522, blue: 0.745)] + wallpapers {
            for isDark in [false, true] {
                for isOnTint in [false, true] {
                    var environment = EnvironmentValues()
                    environment.colorScheme = isDark ? .dark : .light
                    environment.cardAccent = accent
                    environment.isOnTint = isOnTint
                    let words = try XCTUnwrap(AccentText().resolve(in: environment) as? Color).resolve(in: environment).luminance
                    let ground = AccentText.ground(in: environment)
                    XCTAssertGreaterThanOrEqual(
                        (max(words, ground) + 0.05) / (min(words, ground) + 0.05), 4.49, "\(accent) \(isDark) \(isOnTint)"
                    )
                }
            }
        }
    }

    /// Red is for what failed and green for what went well. A warning has its symbol.
    func testOnlyFailureAndSuccessHaveAColorOfTheirOwn() {
        XCTAssertEqual([Tone.neutral, .accent, .warn, .good, .bad].map(\.color), [nil, nil, nil, .success, .failure])
        XCTAssertNotNil(Tone.warn.symbol)
    }

    /// Whatever the accent is.
    @MainActor
    func testWhiteWordsOnTheAccentCanBeRead() {
        for accent in [Color.yellow, .white, .blue, .black, .green] {
            for scheme in [ColorScheme.light, .dark] {
                var environment = EnvironmentValues()
                environment.colorScheme = scheme
                environment.cardAccent = accent
                let ground = ProminentTint.color(in: environment).resolve(in: environment).luminance
                XCTAssertGreaterThanOrEqual(1.05 / (ground + 0.05), 5.19, "\(accent) \(scheme)")
                // The quiet ones of a calendar, on the day that is chosen. None is nearer to the light end.
                let ends = CoverPicture.area(isDrawn: true, in: environment)
                let area = ends[0].mix(with: ends[1], by: 0.12, in: .device).mix(with: .white, by: HoursPlace.chosen, in: .device)
                let words = area.mix(with: .white, by: HoursPlace.quiet, in: .device).resolve(in: environment).luminance
                XCTAssertGreaterThanOrEqual((words + 0.05) / (area.resolve(in: environment).luminance + 0.05), 4.5, "\(accent) \(scheme)")
            }
        }
    }

    /// Black, white and loud covers end up as dark or as light as the words need it.
    func testTheLightOfAPictureIsMadeForTheWords() {
        let red = SIMD4<Float>(1, 0, 0, 1), black = SIMD4<Float>(0, 0, 0, 1), white = SIMD4<Float>(1, 1, 1, 1)
        for pixels in [[black], [white], [red], [black, white], [red, white, black, black]] {
            for isDark in [true, false] {
                let far = CardLight.toned(pixels, isDark: isDark).flatMap { [$0.x, $0.y, $0.z] }.map { isDark ? $0 : 1 - $0 }
                XCTAssertLessThanOrEqual(far.reduce(0, +) / Float(far.count), 0.2, "\(pixels) \(isDark)")
                XCTAssertLessThanOrEqual(far.max() ?? 1, 0.51, "\(pixels) \(isDark)")
            }
        }
        XCTAssertLessThan(CardLight.toned([white], isDark: false)[0].x, 0.9, "a light card can be seen on a white page")
        let shown = CardLight.toned([red], isDark: false)[0]
        XCTAssertGreaterThan(shown.x, shown.y + 0.1, "a light card keeps the color")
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
                    case .section, .row, .grid, .split, .list, .option, .unknown, .disclosure, .pages: break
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
                let hero: [CardNode] = plan.hero.map { [.image(url: $0.url, alt: $0.alt, aspect: .wide)] } ?? []
                let cover: [CardNode] = plan.hasCover ? card.cover.map { [.cover($0)] } ?? [] : []
                let placed = cover + hero + headline + (plan.count.map { [.count($0)] } ?? []) + placed(plan.blocks)
                XCTAssertEqual(placed.map { "\($0)" }.sorted(), nodes.map { "\($0)" }.sorted(), file.lastPathComponent)
            }
        }
    }

    private func placed(_ blocks: [CardBlock]) -> [CardNode] {
        blocks.flatMap { block -> [CardNode] in
            switch block {
            case .part(_, let count, let blocks): (count.map { [.count($0)] } ?? []) + placed(blocks)
            case .rows(let rows), .steps(let rows):
                rows.flatMap { row -> [CardNode] in
                    switch row {
                    case .entry(var item, let facts, let body, let buttons):
                        { item.children = []; return [.item(item)] }()
                            + facts.map(CardNode.badge) + placed(body) + buttons.map(CardNode.button)
                    case .input(let node): [node]
                    case .fold(_, _, _, let blocks): placed(blocks)
                    }
                }
            case .cells(let cells), .split(let cells), .pages(let cells): cells.flatMap(placed)
            case .highlight(let item, let blocks): [.item(item)] + placed(blocks)
            case .facts(let badges): badges.map(CardNode.badge)
            case .buttons(let buttons): buttons.map(CardNode.button)
            // Of an agenda, the buttons of its entries are drawn with it.
            case .single(let node): [node] + node.children
            }
        }
    }
}
