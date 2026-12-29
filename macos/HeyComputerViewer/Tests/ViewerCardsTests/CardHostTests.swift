import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerShared
import XCTest

@MainActor
final class CardHostTests: XCTestCase {
    /// Notes what gets through to the scroller.
    private final class Outside: NSView {
        var wheels = 0
        override var isFlipped: Bool { true }
        override func scrollWheel(with event: NSEvent) { wheels += 1 }
    }

    private var window: NSWindow!
    private var outside: Outside!
    private var requests: [CardRequest] = []
    private var outcome = CardOutcome.accepted

    override func setUp() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        window = NSWindow(contentRect: NSRect(x: -40_000, y: -40_000, width: 720, height: 1_600), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        outside = Outside(frame: NSRect(x: 0, y: 0, width: 720, height: 1_600))
        window.contentView = outside
        requests = []
        outcome = .accepted
    }

    override func tearDown() async throws {
        window.close()
    }

    private func card(_ fixture: String) throws -> Card {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../tests/fixtures/widgets/\(fixture).json").standardizedFileURL
        let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
        return try XCTUnwrap(Card(view: raw["view"]))
    }

    private func host(_ card: Card, input: CardInput = CardInput()) -> CardHostView {
        let view = CardHostView(input: input, copy: SharedCopy.fallback.card, code: CodeColors(), image: { _ in nil }) { [self] request in
            requests.append(request)
            try? await Task.sleep(for: .milliseconds(20))
            return outcome
        }
        view.show(card, abilities: CardAbilities(hasDaemonActions: true), accent: .blue)
        outside.addSubview(view)
        return view
    }

    private func until(_ what: String, line: UInt = #line, _ isTrue: () -> Bool) async {
        for _ in 0..<500 {
            if isTrue() { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("not in 5 s: \(what)", line: line)
    }

    func testTheHeightIsToldAndForeseen() async throws {
        let folder = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../tests/fixtures/widgets/expand").standardizedFileURL
        let templates = try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted()
            .filter { $0.hasPrefix("calendar_") || $0.hasPrefix("merge_request_") }.map { "expand/\($0.dropLast(5))" }
        for fixture in templates + [
            "expand/day_plan", "expand/album_of_the_day", "expand/hue_rooms", "expand/dev_triage", "authored/every_element",
            "authored/search_backend_decision", "authored/lemon_orzo_dinner", "authored/long_texts",
            "expand/weather_days_and_hours", "expand/weather_gaps", "expand/weather_calm_evening",
            "expand/recipe_bread", "expand/recipe_long_words",
        ] {
            for (width, look) in [(900.0, NSAppearance.Name.aqua), (720, .darkAqua), (480, .aqua), (340, .darkAqua), (320, .aqua)] {
                window.appearance = NSAppearance(named: look)
                let view = host(try card(fixture))
                var told: CGFloat?
                view.onHeight = { [weak view] in
                    told = $0
                    view?.setFrameSize(NSSize(width: width, height: $0))
                }
                view.frame = NSRect(x: 0, y: 0, width: width, height: 10)
                await until("a height") { told != nil }
                try? await Task.sleep(for: .milliseconds(100))
                XCTAssertGreaterThan(view.frame.height, 100)
                XCTAssertEqual(view.height(forWidth: width), view.frame.height, accuracy: 1, "\(fixture) at \(width)")
                view.removeFromSuperview()
            }
        }
    }

    /// A week with a full day, made by hand: `current` is a day with little.
    static func week(
        entries: Int = 14, isActive: Bool = true, counts: [Int]? = nil, panes: AnyCodable = [["first": 3, "last": 4, "title": "Trade fair", "look": "solid"]]
    ) -> Card {
        func clock(_ minute: Int) -> String { "\(minute / 60):\(minute % 60 < 10 ? "0" : "")\(minute % 60)" }
        func page(_ day: String, _ count: Int) -> AnyCodable {
            let entries = (0..<count).map { index -> AnyCodable in
                [
                    "when": .string(clock(480 + index * 45)), "when_note": .string(clock(510 + index * 45)), "look": index % 3 == 0 ? "clear" : "solid",
                    "lane": .int(Int64(index % 2)), "faint": .bool(index < 2), "journey": .bool(index == 5), "title": .string("Entry \(index)"),
                    "subtitle": "Room Elbe · Clara Voss, Emil Hartung", "url": "https://example.org/entry",
                    "notes": [["text": "30 min at the same time as another one", "tone": "warn"]],
                    "button": ["type": "button", "name": .string("join.\(day).\(index)"), "label": "Join the call", "icon": "video",
                               "action": ["type": "url", "url": "https://example.org/call"]],
                ]
            }
            return ["children": [["type": "section", "title": .string(day), "children": [
                count == 0 ? ["type": "text", "text": "Nothing planned"] : ["type": "agenda", "entries": .array(entries)],
            ]]]]
        }
        let days = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"], counts = counts ?? [2, 1, entries, 3, 2, 0, 0]
        return Card(view: ["title": "Week 2", "state": isActive ? "active" : "done", "children": [
            ["type": "cover", "over": "Week", "over_note": "11 to 17 January", "figure": "2", "title": "Wednesday is full", "note": "22 entries", "hours": [
                "from": 420, "to": 1_380, "now": 580, "ticks": .array((7...23).map { ["at": .int(Int64($0 * 60)), "text": .string("\($0)")] }),
                "panes": panes,
                "rows": .array(days.indices.map { day in
                    ["label": .string(String(days[day].prefix(3))), "note": .string("\(11 + day)"), "today": .bool(day == 1),
                     "spans": .array((0..<counts[day]).map { index in
                         ["from": .int(Int64(480 + index * 45)), "to": .int(Int64(540 + index * 45)), "lane": .int(Int64(index % 2)), "lanes": 2,
                          "look": index % 3 == 0 ? "clear" : "solid", "title": .string("Entry \(index)")]
                     })]
                }),
            ]],
            ["type": "pages", "current": 1, "pages": .array(days.indices.map { page(days[$0], counts[$0]) })],
            ["type": "row", "children": [["type": "button", "name": "open", "label": "Open in the calendar", "action": ["type": "url", "url": "https://example.org"]]]],
        ]])!
    }

    private static func mergeRequest() -> Card {
        Card(view: ["title": "!482", "state": "active", "children": [
            ["type": "cover", "over": "Timetables without a network", "over_note": "north/app !482", "title": "Ready to merge", "note": "Nothing is open.", "track": [
                "into": "main", "state": "now", "stops": [
                    ["label": "NOR-218", "value": "In review", "state": "plain"], ["label": "Pipeline", "value": "2 warnings", "state": "warn"],
                    ["label": "Approvals", "value": "2 of 2", "state": "done"],
                ],
            ]],
            ["type": "row", "children": [["type": "button", "name": "open", "label": "Open", "action": ["type": "url", "url": "https://example.org"]]]],
        ]])!
    }

    /// Of these it does change with the day, and is told each time.
    func testTheHeightOfAWeekFollowsTheChosenDay() async throws {
        for (width, look) in [(720.0, NSAppearance.Name.darkAqua), (560, .aqua), (360, .darkAqua), (320, .aqua)] {
            window.appearance = NSAppearance(named: look)
            let card = Self.week(), input = CardInput(), view = host(card, input: input)
            var heights: [CGFloat] = []
            view.onHeight = { [weak view] in view?.setFrameSize(NSSize(width: width, height: $0)) }
            view.frame = NSRect(x: 0, y: 0, width: width, height: 10)
            for day in [1, 2, 5] {
                input.choose(row: day, of: card)
                let height = view.height(forWidth: width)
                await until("day \(day) has its height at \(width)") { abs(view.frame.height - height) <= 1 }
                heights.append(height)
            }
            XCTAssertGreaterThan(heights[1], heights[0] + 500)
            XCTAssertLessThan(heights[2], heights[0])
            view.removeFromSuperview()
        }
    }

    func testAMergeRequestHasTheHeightThatIsForeseen() async throws {
        for (width, look) in [(720.0, NSAppearance.Name.darkAqua), (560, .aqua), (360, .darkAqua), (320, .aqua)] {
            window.appearance = NSAppearance(named: look)
            let view = host(Self.mergeRequest())
            view.onHeight = { [weak view] in view?.setFrameSize(NSSize(width: width, height: $0)) }
            view.frame = NSRect(x: 0, y: 0, width: width, height: 10)
            let height = view.height(forWidth: width)
            XCTAssertGreaterThan(height, 200)
            await until("its height at \(width)") { abs(view.frame.height - height) <= 1 }
            view.removeFromSuperview()
        }
    }

    /// The page must not jump when another day is chosen, or another number of servings.
    func testACardIsAsHighWhateverIsChosen() async throws {
        // Today has little to say, and another day much.
        let words = Array(repeating: "Showers from the west", count: 6).joined(separator: ", ")
        let long = try XCTUnwrap(Card(view: ["title": "a", "children": [
            ["type": "cover", "scene": "sun", "figure": "7°", "title": "Sun", "figures": [["label": "Rain", "value": "0"]]],
            ["type": "course", "current": 0, "points": [["label": "Today", "high": 7], ["label": "Tue", "high": 8, "cover": [
                "scene": "rain", "over": "Lund", "over_note": "Tuesday", "figure": "8°", "title": .string(words), "note": .string(words),
                "figures": .array(["Rain", "Wind", "Gusts", "Sun", "Humidity"].map { ["label": .string($0), "value": "4", "unit": "a unit"] }),
            ]]]],
        ]]))
        let weather = try ["expand/weather_rain_week", "expand/weather_gaps", "expand/weather_days_and_hours"].map { ($0, try card($0)) }
        // Not every hour has a picture.
        let night = try XCTUnwrap(Card(view: ["title": "a", "children": [
            ["type": "cover", "scene": "storm", "over": "Lund", "over_note": "Now", "figure": "11°", "title": "Storm", "note": "Until ten", "figures": [["label": "Rain", "value": "0"]]],
            ["type": "course", "per": "hour", "current": 0, "points": [["label": "Now", "high": 11], ["label": "22", "high": -7, "cover": [
                "over": "Lund", "over_note": "At 22", "figure": "−17°", "title": "Cloudy, and still windy in the harbour", "figures": [["label": "Rain", "value": "0"]],
            ]], ["label": "23", "high": 6, "cover": ["scene": "night", "figure": "6°", "title": "Clear"]]]],
        ]]))
        for (fixture, card) in weather + [("long", long), ("night", night)] {
            let input = CardInput(), view = host(card, input: input)
            var courses: [CardNode.Course] = []
            card.walk { if case .course(let course) = $0 { courses.append(course) } }
            for width in [720.0, 340.0, 300.0] {
                let height = view.height(forWidth: width)
                for course in courses {
                    for point in course.points.indices where course.points[point].cover != nil {
                        input.choose(point, in: course, of: card)
                        XCTAssertEqual(input.marked(in: course, of: card), point)
                        XCTAssertEqual(view.height(forWidth: width), height, "\(fixture) \(point) at \(width)")
                        input.choose(point, in: course, of: card)
                    }
                }
            }
            view.removeFromSuperview()
        }
        for fixture in ["expand/recipe_bread", "expand/recipe_pancakes", "expand/recipe_long_words"] {
            let card = try card(fixture), input = CardInput(), view = host(card, input: input), stepper = control("servings", in: card)
            for width in [720.0, 520.0, 340.0] {
                let height = view.height(forWidth: width)
                for level in [1, 6, 12] {
                    input.set(.level(level), of: stepper, in: card)
                    XCTAssertEqual(input.value(of: stepper, in: card), .level(level), fixture)
                    XCTAssertEqual(view.height(forWidth: width), height, "\(fixture) for \(level) at \(width)")
                }
            }
            view.removeFromSuperview()
        }
    }

    func testTheWheelGoesOn() async throws {
        var cards = [("week", Self.week()), ("merge request", Self.mergeRequest())]
        for fixture in ["expand/weather_rain_week", "expand/recipe_negroni", "expand/hue_rooms", "expand/distill_diff", "expand/tasks_journal"] {
            cards.append((fixture, try card(fixture)))
        }
        for (fixture, card) in cards {
            let view = host(card)
            view.frame = NSRect(x: 0, y: 0, width: 720, height: view.height(forWidth: 720))
            view.layoutSubtreeIfNeeded()
            try? await Task.sleep(for: .milliseconds(100))
            var sent = 0
            outside.wheels = 0
            for x in stride(from: 20.0, to: 700, by: 40) {
                for y in stride(from: 10.0, to: view.frame.height, by: 12) {
                    let point = outside.convert(NSPoint(x: x, y: y), to: nil)
                    let raw = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: 5, wheel2: 0, wheel3: 0))
                    let event = try XCTUnwrap(NSEvent(cgEvent: raw))
                    sent += 1
                    outside.hitTest(outside.superview?.convert(point, from: nil) ?? point)?.scrollWheel(with: event)
                }
            }
            XCTAssertGreaterThan(sent, 100)
            XCTAssertEqual(outside.wheels, sent, fixture)
            view.removeFromSuperview()
        }
    }

    // MARK: Actions

    private func control(_ name: String, in card: Card) -> CardNode {
        var found: CardNode?
        card.walk { if $0.name == name { found = $0 } }
        return found!
    }

    private let copy = SharedCopy.fallback.card

    func testAnActionLocksSendsAllValuesAndARefusalTakesTheChangeBack() async throws {
        let card = try card("expand/hue_rooms")
        let input = CardInput()
        let level = control("room.0.level", in: card)
        var release: CheckedContinuation<Void, Never>?
        let perform: CardPerform = { [self] request in
            requests.append(request)
            await withCheckedContinuation { release = $0 }
            return outcome
        }
        input.set(.level(60), of: level, in: card)
        input.run(level, in: card, copy: copy, perform: perform)
        await until("it is sent") { release != nil }
        XCTAssertEqual(requests.last?.control, "room.0.level")
        XCTAssertEqual(requests.last?.values, card.initialValues.merging(["room.0.level": .level(60)]) { $1 })
        XCTAssertTrue(input.isLocked(level))
        XCTAssertFalse(input.isLocked(control("room.0.on", in: card)))
        XCTAssertTrue(input.isLocked(.button(.init(name: "a", label: "a", action: .prompt("a")))))
        input.set(.level(50), of: level, in: card)
        input.run(level, in: card, copy: copy, perform: perform)
        XCTAssertEqual(input.value(of: level, in: card), .level(60))
        release.take()?.resume()
        await until("it is done") { input.running.isEmpty }
        XCTAssertEqual(requests.count, 1)

        outcome = .refused("The bridge does not answer.")
        input.set(.level(10), of: level, in: card)
        input.run(level, in: card, copy: copy, perform: perform)
        await until("it is sent") { release != nil }
        release.take()?.resume()
        await until("it is refused") { input.problem != nil }
        XCTAssertEqual(input.problem, "The bridge does not answer.")
        // Not to what the card says, but to what was taken last.
        XCTAssertEqual(input.value(of: level, in: card), .level(60))
        XCTAssertEqual(input.values(in: card)["room.0.level"], .level(60))
    }

    /// What was sent is what the turn does, so it stays as it was until that is over.
    func testTheInputsOfACardAreLockedUntilItsTurnIsOver() async throws {
        let card = try card("expand/day_plan")
        let inputs = CardInputs()
        let input = inputs.input(of: CardKey(turn: .id(1), card: "plan"))
        let other = inputs.input(of: CardKey(turn: .id(2), card: "plan"))
        let task = control("task.0", in: card)
        let confirm = control("confirm", in: card)
        var release: CheckedContinuation<Void, Never>?
        let perform: CardPerform = { [self] _ in
            await withCheckedContinuation { release = $0 }
            return outcome
        }
        func press(_ result: CardOutcome, startsTurn: Bool) async {
            outcome = result
            input.run(confirm, in: card, copy: copy, perform: perform)
            await until("it is sent") { release != nil }
            XCTAssertTrue(input.isLocked(task))
            XCTAssertFalse(other.isLocked(task))
            input.set(.tick(false), of: task, in: card)
            XCTAssertEqual(input.value(of: task, in: card), .tick(true))
            inputs.isAnswering = startsTurn
            release.take()?.resume()
            await until("it is answered") { input.running.isEmpty }
        }
        await press(.refused("No."), startsTurn: false)
        XCTAssertFalse(input.isLocked(task))
        await press(.accepted, startsTurn: true)
        XCTAssertTrue(input.isLocked(task))
        XCTAssertFalse(other.isLocked(task))
        inputs.isAnswering = false
        XCTAssertFalse(input.isLocked(task))
        // The turn was over before the reply came.
        await press(.accepted, startsTurn: false)
        XCTAssertFalse(input.isLocked(task))
    }

    func testTheComposerGetsWhatWasChanged() async throws {
        let card = try card("expand/day_plan")
        let input = CardInput()
        let iterate = control("iterate", in: card)
        let perform: CardPerform = { [self] request in
            requests.append(request)
            return .accepted
        }
        input.run(iterate, in: card, copy: copy, perform: perform)
        await until("it is there") { requests.count == 1 }
        input.set(.tick(false), of: control("task.0", in: card), in: card)
        input.set(.tick(true), of: control("block.1", in: card), in: card)
        input.run(iterate, in: card, copy: copy, perform: perform)
        await until("it is there") { requests.count == 2 }
        let texts = requests.map { request -> String? in
            if case .compose(let text, _) = request.action { text } else { nil }
        }
        XCTAssertEqual(texts, ["", "Changes on the card:\n✗ Review the exporter fix\n✓ Run"])
    }

    private func all<Kind: NSView>(_ kind: Kind.Type, in view: NSView) -> [Kind] {
        ((view as? Kind).map { [$0] } ?? []) + view.subviews.flatMap { all(kind, in: $0) }
    }

    /// One of up to five is chosen in a segmented control, also on a narrow card.
    func testAChoiceShowsAllThatCanBeChosen() async throws {
        let card = try card("authored/living_room_scene")
        let preset = control("scene.preset", in: card)
        for width in [720, 340] as [CGFloat] {
            let input = CardInput()
            let view = host(card, input: input)
            view.frame = NSRect(x: 0, y: 0, width: width, height: view.height(forWidth: width))
            view.layoutSubtreeIfNeeded()
            let found = all(NSSegmentedControl.self, in: view)
            XCTAssertEqual(found.count, 1, "\(width)")
            let control = try XCTUnwrap(found.first)
            XCTAssertEqual((0..<control.segmentCount).map { control.label(forSegment: $0) }, ["Reading", "Dinner", "Movie night", "Wind down"])
            XCTAssertGreaterThanOrEqual(control.frame.width, control.intrinsicContentSize.width)
            XCTAssertTrue(view.bounds.insetBy(dx: 16, dy: 0).contains(control.convert(control.bounds, to: view)))
            XCTAssertEqual(control.selectedSegment, 0)
            control.selectedSegment = 2
            control.sendAction(control.action, to: control.target)
            XCTAssertEqual(input.value(of: preset, in: card), .text("movie"))
            view.removeFromSuperview()
        }
    }

    /// The segment that is chosen can be clicked again.
    func testOnlyAChangeIsSent() async throws {
        let card = try card("expand/hue_rooms")
        let view = host(card)
        view.frame = NSRect(x: 0, y: 0, width: 720, height: view.height(forWidth: 720))
        view.layoutSubtreeIfNeeded()
        let control = try XCTUnwrap(all(NSSegmentedControl.self, in: view).first)
        let chosen = control.selectedSegment
        control.sendAction(control.action, to: control.target)
        try? await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(requests.count, 0)
        control.selectedSegment = chosen == 0 ? 1 : 0
        control.sendAction(control.action, to: control.target)
        await until("it is sent") { requests.count == 1 }
    }

    /// Whatever the labels are, nothing is wider than the card.
    func testLongTextsStayOnTheCard() async throws {
        let label = String(repeating: "abcdefghi ", count: 12)
        func choice(_ name: String, _ options: [String]) -> AnyCodable {
            ["type": "choice", "name": .string(name), "label": .string(label), "value": "0", "children": .array(
                options.indices.map { ["type": "option", "value": .string("\($0)"), "label": .string(options[$0])] }
            )]
        }
        let longest = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            choice("two", [label, "b"]), choice("seven", [label] + (1...6).map { "\($0)" }), choice("short", ["Keep", "Replace"]),
            ["type": "slider", "name": "s", "label": .string(label), "min": 0, "max": 9, "step": 1, "value": 5, "unit": .string(label)],
        ]]))
        func words(_ count: Int) -> AnyCodable { .string(String(label.prefix(count)).trimmingCharacters(in: .whitespaces)) }
        func template(_ url: AnyCodable?, hasScene: Bool = true) throws -> Card {
            var cover: [String: AnyCodable] = ["type": "cover", "scene": "dusk", "title": .string(label + "a"), "over": words(80), "note": words(120)]
            if !hasScene { cover["scene"] = nil }
            return try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
                .object(cover.merging(url.map { ["url": $0] } ?? [:]) { $1 }),
                ["type": "course", "current": 0, "amount_label": words(120), "extra_label": words(120), "points": [
                    ["label": "Today", "high": 7, "amount": 5, "amount_text": "5", "extra": "4"], ["label": "Tue", "high": 8],
                ]],
                choice("short", ["Keep", "Replace"]),
            ]]))
        }
        let photo = try template("https://example.org/a.png"), scene = try template(nil), bare = try template(nil, hasScene: false)
        XCTAssertEqual([photo.cover?.url != nil, scene.cover?.url != nil], [true, false])
        for card in [longest, try card("authored/long_texts"), photo, scene, bare] {
            for width in [340, 464, 728] as [CGFloat] {
                let view = host(card)
                view.frame = NSRect(x: 0, y: 0, width: width, height: view.height(forWidth: width))
                view.layoutSubtreeIfNeeded()
                // The menus are no views of AppKit, but one that is too wide moves these too.
                let controls = all(NSControl.self, in: view)
                XCTAssertFalse(controls.isEmpty)
                for control in controls {
                    let place = control.convert(control.bounds, to: view)
                    XCTAssertGreaterThanOrEqual(place.minX, 19, "\(type(of: control)) at \(width)")
                    XCTAssertLessThanOrEqual(place.maxX, width - 19, "\(type(of: control)) at \(width)")
                }
                let labels = all(NSSegmentedControl.self, in: view).map { control in
                    (0..<control.segmentCount).map { control.label(forSegment: $0) }
                }
                XCTAssertTrue(labels.contains(["Keep", "Replace"]), "\(width)")
                view.removeFromSuperview()
            }
        }
    }

    /// How wide a view is that is offered so much. What asks for more is cut, or moves all of its card.
    private func width(of view: some View, in width: CGFloat) async -> CGFloat {
        var found: CGFloat?
        let host = NSHostingView(rootView: view.onGeometryChange(for: CGFloat.self, of: \.size.width) { found = $0 }.frame(width: width))
        host.frame = NSRect(x: 0, y: 0, width: width, height: 900)
        outside.addSubview(host)
        host.layoutSubtreeIfNeeded()
        await until("it has a width") { found != nil }
        host.removeFromSuperview()
        return found ?? .infinity
    }

    func testNoTextOfATemplateAsksForMoreThanThereIs() async throws {
        let long = String(repeating: "Slowly braised celery ", count: 6), word = String(repeating: "Karamell", count: 5)
        XCTAssertEqual([long.count, word.count], [132, 40])
        for title in ["Negroni", long, long + long, word] {
            for most in [54, 42] as [CGFloat] {
                for room in [296, 256, 676] as [CGFloat] {
                    let width = await width(of: TitleView(title: title, most: most), in: room)
                    XCTAssertLessThanOrEqual(width, room, "\(title.count) characters of at most \(most) in \(room)")
                }
            }
        }
        for count in [1, 2, 3, 24] {
            let points = (0..<count).map { CardNode.Point(label: "\($0)", high: 7, amount: 30, amountText: "0.1", extra: "33") }
            let width = await width(of: CourseView(course: CardNode.Course(points: points)), in: 256)
            XCTAssertLessThanOrEqual(width, 256, "\(count) points")
        }
        let full = Self.week()
        guard case .pages(let pages) = full.children[1], case .section(_, let days) = pages.pages[2][0], case .agenda(let entries) = days[0],
              let hours = full.cover?.hours, let track = Self.mergeRequest().cover?.track
        else { return XCTFail() }
        var agenda = await width(of: AgendaView(entries: entries), in: 256)
        XCTAssertLessThanOrEqual(agenda, 256)
        agenda = await width(of: AgendaView(entries: [CardNode.Entry(when: "from 7:35", look: .solid, title: long + word, subtitle: word + word)]), in: 256)
        XCTAssertLessThanOrEqual(agenda, 256)
        let people = [CardNode.PeopleGroup(label: long, answer: .yes, people: [CardNode.Person(name: long, initials: "SB", note: word)], more: "+12")]
        let rest = [
            await width(of: HoursView(hours: hours), in: 256), await width(of: PeopleView(groups: people), in: 256),
            await width(of: TrackView(track: track, rim: 1), in: 296),
        ]
        XCTAssertTrue(zip(rest, [256, 256, 296]).allSatisfy(<=), "\(rest)")
        let stepper = CardNode.Stepper(
            name: "servings", label: "Servings", value: 1, min: 1, max: 2, texts: ["1 kleine Gläser zu je zwei", "2 kleine Gläser zu je zwei"]
        )
        let own = await width(of: StepperView(stepper: stepper), in: 400)
        XCTAssertGreaterThan(own, 180)
        let least = await width(of: StepperView(stepper: stepper), in: 180)
        XCTAssertLessThanOrEqual(least, 180)
    }

    /// It has no shape, so nobody aims at its letters.
    func testAButtonOfWordsIsAsEasyToHitAsOneWithAShape() async throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "button", "name": "b", "label": "Weather", "action": ["type": "prompt", "text": "b"]],
        ]]))
        let view = host(card)
        view.frame = NSRect(x: 0, y: 0, width: 340, height: view.height(forWidth: 340))
        view.layoutSubtreeIfNeeded()
        // Far from any screen, but without it no click gets through.
        window.orderBack(nil)
        try? await Task.sleep(for: .milliseconds(200))
        var hits = 0
        for y in stride(from: 1.0, to: view.frame.height, by: 2) {
            let point = view.convert(NSPoint(x: 40, y: y), to: nil)
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                window.sendEvent(try XCTUnwrap(NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseDown ? 1 : 0
                )))
            }
            // Until it has run, it takes no other click.
            try? await Task.sleep(for: .milliseconds(80))
            if !requests.isEmpty { hits += 1 }
            requests = []
        }
        XCTAssertGreaterThanOrEqual(hits * 2, 24)
    }

    /// Its buttons are gone then, and with them the cells that had nothing else.
    func testNoEmptyCellIsLeftOnASupersededCard() throws {
        func height(_ cells: [AnyCodable], isSuperseded: Bool) throws -> CGFloat {
            let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [["type": "grid", "children": .array(cells)]]]))
            let view = host(card)
            view.show(card, isSuperseded: isSuperseded, abilities: CardAbilities(hasDaemonActions: true), accent: .blue)
            defer { view.removeFromSuperview() }
            // Too narrow for two beside each other.
            return view.height(forWidth: 220)
        }
        let words: AnyCodable = ["type": "section", "title": "One", "children": [["type": "text", "text": "words"]]]
        let button: AnyCodable = ["type": "button", "name": "b", "label": "b", "action": ["type": "prompt", "text": "b"]]
        let buttons: AnyCodable = ["type": "section", "children": [button, ["type": "row", "children": [button]]]]
        XCTAssertGreaterThan(try height([words, buttons], isSuperseded: false), try height([words], isSuperseded: false) + 20)
        XCTAssertEqual(try height([words, buttons], isSuperseded: true), try height([words], isSuperseded: true))
        XCTAssertLessThan(try height([buttons, buttons], isSuperseded: true), try height([words], isSuperseded: true))
    }

    /// As for somebody who uses VoiceOver: without, SwiftUI gives no elements.
    private func useVoiceOver(_ isOn: Bool) {
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: isOn, with: "AXEnhancedUserInterface")
    }

    private func labels(in element: AnyObject) -> [String] {
        [element.accessibilityLabel?()].compactMap(\.self) + (element.accessibilityChildren?() ?? []).flatMap { labels(in: $0 as AnyObject) }
    }

    /// It is drawn in three parts.
    func testTheLargeNumberIsSaidAsOne() async throws {
        let card = try card("expand/weather_snow_week"), view = host(card), figure = try XCTUnwrap(card.cover?.figure)
        XCTAssertEqual(figure, "−4°")
        view.frame = NSRect(x: 0, y: 0, width: 720, height: view.height(forWidth: 720))
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        await until("it is said") { labels(in: view).contains(figure) }
        XCTAssertTrue(Set(labels(in: view)).isDisjoint(with: ["−", "4", "°"]))
        // And each of the small ones with the word for it.
        XCTAssertTrue(texts(in: view).contains("Gefühlt, −9 °C"), "\(texts(in: view))")
    }

    /// Its amounts do not go as far as the stepper.
    func testARowWithoutAnAmountSaysWhatItSaidBefore() async throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "stepper", "name": "servings", "label": "Servings", "min": 1, "max": 2, "value": 1, "texts": ["1 glass", "2 glasses"]],
            ["type": "list", "children": [
                ["type": "item", "title": "Gin", "meta": "a dash", "portion": ["of": "servings", "amounts": ["30"], "units": ["ml"]]],
            ]],
        ]]))
        let input = CardInput(), view = host(card, input: input)
        view.frame = NSRect(x: 0, y: 0, width: 340, height: 300)
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        func says(_ text: String) -> Bool { texts(in: view).contains { $0.contains(text) } }
        await until("it has its amount") { says("30\u{A0}ml") }
        XCTAssertFalse(says("a dash"))
        input.set(.level(2), of: control("servings", in: card), in: card)
        await until("it has none") { says("a dash") }
        XCTAssertFalse(says("30"))
    }

    /// Words are the value of their element, and other things have a label.
    private func texts(in element: AnyObject) -> [String] {
        [element.accessibilityLabel?(), (element as? NSObject)?.value(forKey: "accessibilityValue") as? String].compactMap(\.self)
            + (element.accessibilityChildren?() ?? []).flatMap { texts(in: $0 as AnyObject) }
    }

    func testADaySaysItsNumbersAndCanBePressed() async throws {
        let weather = try card("expand/weather_gaps"), input = CardInput(), view = host(weather, input: input)
        guard case .course(let course)? = weather.children.first(where: { if case .course = $0 { true } else { false } }) else { return XCTFail() }
        view.frame = NSRect(x: 0, y: 0, width: 720, height: view.height(forWidth: 720))
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        func all(_ element: AnyObject) -> [AnyObject] {
            [element] + (element.accessibilityChildren?() ?? []).flatMap { all($0 as AnyObject) }
        }
        func labels() -> [String] { all(view).compactMap { $0.accessibilityLabel?() } }
        await until("the days are there") { labels().contains { $0.hasPrefix("Mo, ") } }
        let monday = try XCTUnwrap(labels().first { $0.hasPrefix("Mo, ") })
        for part in [course.points[4].cover?.title, "12°", "5°", "Regen in mm 1,1", "Böen in km/h 78"] {
            XCTAssertTrue(monday.contains(try XCTUnwrap(part)), "\(part ?? "") in \(monday)")
        }
        XCTAssertFalse(labels().contains("12°"), "nothing is said twice")
        XCTAssertEqual(all(view).first { $0.accessibilityLabel?() == monday }?.accessibilityPerformPress?(), true)
        await until("it is chosen") { input.marked(in: course, of: weather) == 4 }
    }

    func testADayOfAWeekSaysItsNameAndCanBePressed() async throws {
        let card = Self.week(entries: 3), input = CardInput(), view = host(card, input: input)
        view.frame = NSRect(x: 0, y: 0, width: 720, height: 1_200)
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        func all(_ element: AnyObject) -> [AnyObject] {
            [element] + (element.accessibilityChildren?() ?? []).flatMap { all($0 as AnyObject) }
        }
        func labels() -> [String] { all(view).compactMap { $0.accessibilityLabel?() } }
        await until("the days are there") { labels().contains { $0.hasPrefix("Wednesday, ") } }
        XCTAssertTrue(labels().contains("Wednesday, Entry 0, Entry 1, Entry 2"), "\(labels())")
        XCTAssertTrue(labels().contains("Thursday, Trade fair, Entry 0, Entry 1, Entry 2"))
        XCTAssertFalse(labels().contains { ["Wed", "13", "8", "23"].contains($0) }, "the drawing is not said")
        let isPressed = all(view).first { $0.accessibilityLabel?()?.hasPrefix("Wednesday, ") == true }?.accessibilityPerformPress?()
        XCTAssertEqual(isPressed, true)
        await until("its entries are there") { labels().contains { $0.contains("9:30") } }
        XCTAssertEqual(input.page(of: card), 2)
        // Each entry is one thing to say, and what can be done with it goes with it.
        let entry = try XCTUnwrap(all(view).first { $0.accessibilityLabel?()?.contains("9:30") == true })
        let words = try XCTUnwrap(entry.accessibilityLabel?())
        for part in ["Entry 2", "10:00", "Room Elbe", "same time"] { XCTAssertTrue(words.contains(part), "\(part) in \(words)") }
        XCTAssertEqual((entry.accessibilityCustomActions?() ?? []).map(\.name), ["Entry 2", "Join the call"])
    }

    /// One click, on the row and not only on its words.
    func testADayOfAWeekCanBeClicked() async throws {
        let card = Self.week(), input = CardInput(), view = host(card, input: input)
        view.onHeight = { [weak view] in view?.setFrameSize(NSSize(width: 720, height: $0)) }
        view.frame = NSRect(x: 0, y: 0, width: 720, height: view.height(forWidth: 720))
        view.layoutSubtreeIfNeeded()
        // Far from any screen, but without it no click gets through.
        window.orderBack(nil)
        try? await Task.sleep(for: .milliseconds(200))
        func click(_ x: CGFloat, _ y: CGFloat) async throws {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                window.sendEvent(try XCTUnwrap(NSEvent.mouseEvent(
                    with: type, location: view.convert(NSPoint(x: x, y: y), to: nil), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseDown ? 1 : 0
                )))
            }
            try? await Task.sleep(for: .milliseconds(80))
        }
        window.makeFirstResponder(nil)
        var chosen: Set<Int> = []
        for y in stride(from: 150.0, to: 420, by: 15) {
            try await click(690, y)
            if let page = input.page(of: card) { chosen.insert(page) }
        }
        XCTAssertEqual(chosen, Set(0..<7))
        XCTAssertTrue(window.firstResponder === window, "a click leaves the keyboard where it is")
        XCTAssertTrue(requests.isEmpty, "nobody is told")
    }

    /// Without the keyboard navigation of the system too, as in a list.
    func testTheKeysChooseADayOfAWeek() async throws {
        let card = Self.week(), input = CardInput(), view = host(card, input: input)
        view.frame = NSRect(x: 0, y: 0, width: 720, height: view.height(forWidth: 720))
        view.layoutSubtreeIfNeeded()
        window.orderBack(nil)
        try? await Task.sleep(for: .milliseconds(200))
        func press(_ key: UInt16, _ character: String) async throws -> Int? {
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                window.sendEvent(try XCTUnwrap(NSEvent.keyEvent(
                    with: type, location: .zero, modifierFlags: key > 120 ? [.function, .numericPad] : [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, characters: character, charactersIgnoringModifiers: character,
                    isARepeat: false, keyCode: key
                )))
            }
            try? await Task.sleep(for: .milliseconds(60))
            return input.page(of: card)
        }
        func down() async throws -> Int? { try await press(125, "\u{F701}") }
        func up() async throws -> Int? { try await press(126, "\u{F700}") }
        var pages = [try await press(48, "\t")]
        XCTAssertTrue((window.firstResponder as? NSView)?.isDescendant(of: view) == true)
        for _ in 0..<6 { pages.append(try await down()) }
        XCTAssertEqual(pages, [1, 2, 3, 4, 5, 6, 6], "it stops at the last one")
        pages = []
        for _ in 0..<7 { pages.append(try await up()) }
        XCTAssertEqual(pages, [5, 4, 3, 2, 1, 0, 0])
        for (key, character) in [(36, "\r"), (49, " "), (76, "\u{3}")] as [(UInt16, String)] {
            input.choose(row: 4, of: card)
            pages = [try await press(key, character), try await press(key, character)]
            XCTAssertEqual(pages, [1, 1], "\(key) goes back, and does nothing on the card's own day")
        }
        input.choose(row: 4, of: card)
        XCTAssertTrue(view.showOwnPage())
        XCTAssertFalse(view.showOwnPage())
        XCTAssertEqual(input.page(of: card), 1)
        XCTAssertTrue(requests.isEmpty, "nobody is told")
    }

    /// Three talks of the same name are three. What stands beside the hours too is said once.
    func testADaySaysEachOfItsEntries() async throws {
        let entries = ["Trade fair", "1:1", "1:1", "1:1"].map { ["title": .string($0)] as AnyCodable }
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "cover", "title": "a", "hours": [
                "from": 420, "to": 1_380, "panes": [["first": 0, "last": 0, "title": "Trade fair"], ["first": 0, "last": 0, "title": "Holidays"]],
                "rows": [["label": "Mon", "aside": "1:1"], ["label": "Tue"]],
            ]],
            ["type": "pages", "current": 1, "pages": [
                ["children": [["type": "section", "title": "Monday", "children": [["type": "agenda", "entries": .array(entries)]]]]],
                ["children": [["type": "text", "text": "Nothing planned"]]],
            ]],
        ]]))
        let view = host(card)
        view.frame = NSRect(x: 0, y: 0, width: 720, height: 700)
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        await until("the days are there") { labels(in: view).contains { $0.hasPrefix("Monday") } }
        XCTAssertEqual(labels(in: view).first { $0.hasPrefix("Monday") }, "Monday, Holidays, Trade fair, 1:1, 1:1, 1:1")
    }

    /// What was planned can be cancelled. The days are there all the same.
    func testAWeekWithoutAnyBlocksHasItsDays() async throws {
        let card = Self.week(counts: [0, 0, 0, 0, 0, 0, 0], panes: []), input = CardInput(), view = host(card, input: input)
        let cover = try XCTUnwrap(card.cover)
        XCTAssertTrue(cover.hasHours(in: card))
        XCTAssertFalse(cover.hasHours(in: nil))
        view.frame = NSRect(x: 0, y: 0, width: 720, height: 900)
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        await until("the days are there") { labels(in: view).contains("Sunday, Nothing planned") }
        XCTAssertEqual(pressable("Sunday, Nothing planned", in: view)?.accessibilityPerformPress?(), true)
        await until("it is chosen") { input.page(of: card) == 6 }
    }

    /// What the axis does not reach is not on it, not even at its edge.
    func testWhatIsOutsideOfTheHoursIsNotDrawn() throws {
        var hours = try XCTUnwrap(Self.week().cover?.hours)
        let spans = [(300, 400), (300, 420), (300, 430), (600, 600), (1_370, 1_500), (1_380, 1_400), (1_390, 1_390)]
        hours.rows[0].spans = spans.map { CardNode.Hours.Span(from: $0.0, to: $0.1) }
        for (now, shown) in [(370, nil), (420, 420), (1_380, 1_380), (1_410, nil)] as [(Int, Int?)] {
            hours.now = now
            let place = HoursPlace(hours: hours, width: 600)
            XCTAssertEqual(place.hours.now, shown)
            XCTAssertEqual(place.hours.rows[0].spans.map(\.from), [300, 600, 1_370])
            XCTAssertEqual(place.hours.rows[0].spans.first?.to, 430)
        }
    }

    private func pressable(_ label: String, in element: AnyObject) -> AnyObject? {
        if element.accessibilityLabel?() == label { return element }
        return (element.accessibilityChildren?() ?? []).lazy.compactMap { self.pressable(label, in: $0 as AnyObject) }.first
    }

    /// Its days can be looked at, and a link goes on working, as on every card that is over.
    func testAWeekThatIsOverCanBeRead() async throws {
        for isSuperseded in [false, true] {
            requests = []
            let card = Self.week(isActive: false), input = CardInput(), view = host(card, input: input)
            view.show(card, isSuperseded: isSuperseded, abilities: CardAbilities(isAnswering: true), accent: .blue)
            view.frame = NSRect(x: 0, y: 0, width: 720, height: 1_500)
            view.layoutSubtreeIfNeeded()
            useVoiceOver(true)
            defer { useVoiceOver(false) }
            let day = "Thursday, Trade fair, Entry 0, Entry 1, Entry 2"
            await until("the days are there") { labels(in: view).contains(day) }
            XCTAssertEqual(pressable(day, in: view)?.accessibilityPerformPress?(), true)
            await until("its entries are there") { input.page(of: card) == 3 && entry("9:30", in: view) != nil }
            let join = try XCTUnwrap(entry("9:30", in: view)?.accessibilityCustomActions?()?.first { $0.name == "Join the call" })
            if let handler = join.handler { XCTAssertTrue(handler()) } else { _ = join.target?.perform(join.selector, with: join) }
            await until("the call is opened") { !requests.isEmpty }
            XCTAssertEqual(requests.map(\.action), [.url("https://example.org/call")])
            view.removeFromSuperview()
        }
    }

    private func entry(_ words: String, in element: AnyObject) -> AnyObject? {
        if element.accessibilityLabel?()?.contains(words) == true { return element }
        return (element.accessibilityChildren?() ?? []).lazy.compactMap { self.entry(words, in: $0 as AnyObject) }.first
    }

    func testAFoldSaysWhetherItIsOpen() async throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "disclosure", "title": "More", "children": [["type": "text", "text": "words"]]],
        ]]))
        let view = host(card)
        view.frame = NSRect(x: 0, y: 0, width: 340, height: 300)
        view.layoutSubtreeIfNeeded()
        useVoiceOver(true)
        defer { useVoiceOver(false) }
        // They are of a class of SwiftUI's own, which has the methods but not the protocol.
        func triangle(_ element: AnyObject) -> AnyObject? {
            if element.accessibilityRole?() == .disclosureTriangle { return element }
            return element.accessibilityChildren?()?.lazy.compactMap { triangle($0 as AnyObject) }.first
        }
        func value() -> Int? { (triangle(view) as? NSObject)?.value(forKey: "accessibilityValue") as? Int }
        await until("it is there") { triangle(view) != nil }
        XCTAssertEqual(value(), 0)
        XCTAssertEqual(triangle(view)?.accessibilityLabel?(), "More")
        XCTAssertEqual(triangle(view)?.accessibilityPerformPress?(), true)
        await until("it is open") { value() == 1 }
    }

    func testASentLineIsGone() async throws {
        let card = try card("expand/tasks_journal")
        let input = CardInput()
        let add = control("add", in: card)
        input.set(.text("Buy stamps"), of: add, in: card)
        // The card with the new task is there before the field hears that it was added.
        var newer = card
        newer.title += " (4)"
        let perform: CardPerform = { [self] request in
            requests.append(request)
            if outcome == .accepted { input.cardChanged(to: newer, from: card) }
            return outcome
        }
        outcome = .refused("No.")
        input.run(add, in: card, copy: copy, perform: perform)
        await until("it is refused") { input.problem != nil }
        XCTAssertEqual(input.value(of: add, in: card), .text("Buy stamps"))
        outcome = .accepted
        input.run(add, in: card, copy: copy, perform: perform)
        await until("it is sent") { input.running.isEmpty && requests.count == 2 }
        XCTAssertEqual(requests.last?.values["add"], .text("Buy stamps"))
        XCTAssertEqual(input.value(of: control("add", in: newer), in: newer), .text(""))
    }

    func testASlowPictureDoesNotReplaceTheNextOne() async throws {
        func picture(_ color: NSColor) -> NSImage {
            NSImage(size: NSSize(width: 10, height: 10), flipped: false) { color.setFill(); $0.fill(); return true }
        }
        func card(_ name: String) throws -> Card {
            try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
                ["type": "image", "url": .string("https://example.org/\(name).png"), "alt": "a", "aspect": "square"],
            ]]))
        }
        let (red, blue) = (picture(.red), picture(.blue))
        var release: CheckedContinuation<Void, Never>?
        var loaded = 0
        let view = CardHostView(input: CardInput(), copy: copy, code: CodeColors(), image: { url in
            if url.lastPathComponent == "old.png" { await withCheckedContinuation { release = $0 } }
            loaded += 1
            return url.lastPathComponent == "old.png" ? red : blue
        }, perform: { _ in .accepted })
        view.show(try card("old"), abilities: CardAbilities(), accent: .blue)
        view.frame = NSRect(x: 0, y: 0, width: 300, height: 340)
        outside.addSubview(view)
        await until("the first is asked for") { release != nil }
        view.show(try card("new"), abilities: CardAbilities(), accent: .blue)
        await until("the second is there") { loaded == 1 }
        release.take()?.resume()
        await until("the first is there") { loaded == 2 }
        try await Task.sleep(for: .milliseconds(100))
        let bitmap = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: bitmap)
        let color = try XCTUnwrap(bitmap.colorAt(x: bitmap.pixelsWide / 3, y: bitmap.pixelsHigh / 2)?.usingColorSpace(.deviceRGB))
        XCTAssertGreaterThan(color.blueComponent, color.redComponent)
    }

    func testAPictureIsNeverMoreThanAskedFor() async {
        let loader = CardImageLoader()
        for url in ["http://example.org/a.png", "file:///etc/hosts", "data:image/png;base64,AA=="] {
            let image = await loader.image(at: URL(string: url)!)
            XCTAssertNil(image)
        }
        XCTAssertNil(CardImageLoader.decode(Data("<svg/>".utf8), as: .hero))
    }

    /// The scenes are files of the app, found by their names only.
    func testEverySceneIsThereAndNothingElse() async throws {
        let folder = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../assets/scenes").standardizedFileURL
        let loader = CardImageLoader(scene: { folder.appendingPathComponent("\($0.rawValue).webp") })
        for scene in CardScene.allCases {
            let image = await loader.image(at: try XCTUnwrap(URL(string: scene.address)))
            XCTAssertEqual(image?.size.width, 1_456, scene.rawValue)
        }
        for url in ["scene:../copy.json", "scene:lava", "scene:citrus", "scene:"] {
            let image = await loader.image(at: try XCTUnwrap(URL(string: url)))
            XCTAssertNil(image, url)
        }
    }

    /// The server of a photo can be slow, or never answer.
    func testASceneIsThereUntilThePhotoIs() async throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "cover", "url": "https://example.org/slow.png", "scene": "dusk", "title": "Pesto"],
        ]]))
        func picture(_ color: NSColor) -> NSImage {
            NSImage(size: NSSize(width: 10, height: 10), flipped: false) { color.setFill(); $0.fill(); return true }
        }
        let (scene, photo) = (picture(.red), picture(.blue))
        var release: CheckedContinuation<Void, Never>?
        let view = CardHostView(input: CardInput(), copy: copy, code: CodeColors(), image: { url in
            if url.scheme == "scene" { return scene }
            await withCheckedContinuation { release = $0 }
            return photo
        }, perform: { _ in .accepted })
        view.show(card, abilities: CardAbilities(), accent: .green)
        view.frame = NSRect(x: 0, y: 0, width: 340, height: 500)
        outside.addSubview(view)
        /// In the middle of the head.
        func color() -> NSColor? {
            guard let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return nil }
            view.cacheDisplay(in: view.bounds, to: bitmap)
            return bitmap.colorAt(x: bitmap.pixelsWide / 2, y: bitmap.pixelsHigh / 5)?.usingColorSpace(.deviceRGB)
        }
        await until("the photo is asked for") { release != nil }
        await until("the scene is shown") { color().map { $0.redComponent > 0.8 && $0.blueComponent < 0.3 } == true }
        release.take()?.resume()
        await until("the photo is shown") { color().map { $0.blueComponent > 0.8 && $0.redComponent < 0.3 } == true }
    }

    /// Offline, a recipe has the scene in the place of its photo.
    func testASceneStandsInForAPhoto() async throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "cover", "url": "https://example.org/gone.png", "scene": "dusk", "title": "Negroni"],
        ]]))
        var asked: [String] = []
        let image = NSImage(size: NSSize(width: 10, height: 10), flipped: false) { NSColor.red.setFill(); $0.fill(); return true }
        let view = CardHostView(input: CardInput(), copy: copy, code: CodeColors(), image: { url in
            asked.append(url.absoluteString)
            return url.scheme == "scene" ? image : nil
        }, perform: { _ in .accepted })
        view.show(card, abilities: CardAbilities(), accent: .blue)
        view.frame = NSRect(x: 0, y: 0, width: 340, height: 500)
        outside.addSubview(view)
        await until("both are asked for") { asked == ["scene:dusk", "https://example.org/gone.png"] }
        XCTAssertNotNil(CardPicture(known: "scene:dusk", .head)?.image)
    }

    nonisolated private static func png(_ width: Int, _ height: Int) -> Data {
        NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8, samplesPerPixel: 4,
            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        )!.representation(using: .png, properties: [:])!
    }

    func testAPictureIsAsLargeAsItIsShown() {
        func size(_ width: Int, _ height: Int, _ size: PictureSize) -> [Int?] {
            let picture = CardImageLoader.decode(Self.png(width, height), as: size)
            return [picture?.width, picture?.height]
        }
        XCTAssertEqual(size(3_000, 1_500, .hero), [1_456, 728])
        XCTAssertEqual(size(3_000, 1_500, .cover), [720, 360])
        XCTAssertEqual(size(1_000, 1_000, .cover), [360, 360])
        XCTAssertEqual(size(3_000, 1_500, .whole), [1_600, 800])
        XCTAssertEqual(size(200, 100, .hero), [200, 100])
    }

    /// Gives a large picture, whatever is asked for.
    private final class Server: URLProtocol {
        nonisolated(unsafe) static var data = Data()
        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func stopLoading() {}
        override func startLoading() {
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: nil)!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Self.data)
            client?.urlProtocolDidFinishLoading(self)
        }
    }

    /// Counted is what the main thread worked and not how long that took: on a busy machine everything
    /// takes long.
    func testAPictureIsNotDecodedOnTheMainThread() async throws {
        func worked() -> UInt64 { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) }
        Server.data = Self.png(6_000, 4_500)
        let before = worked()
        XCTAssertNotNil(CardImageLoader.decode(Server.data, as: .hero))
        let decoding = worked() - before
        let loader = Self.loader(), url = try XCTUnwrap(URL(string: "https://example.org/large.png"))
        let start = worked()
        let image = await loader.image(at: url)
        XCTAssertLessThan(worked() - start, decoding / 2, "it takes \(decoding) ns")
        XCTAssertEqual(image?.size.width, 1_456)
    }

    /// The system empties its own whenever it needs the memory.
    private final class Kept: NSCache<NSString, NSImage> {
        private var images: [NSString: NSImage] = [:]
        override func object(forKey key: NSString) -> NSImage? { images[key] }
        override func setObject(_ image: NSImage, forKey key: NSString, cost: Int) { images[key] = image }
        override func removeObject(forKey key: NSString) { images[key] = nil }
    }

    func testAPictureIsThereAtOnceTheSecondTime() async throws {
        Server.data = Self.png(400, 200)
        let loader = Self.loader(cache: Kept()), url = try XCTUnwrap(URL(string: "https://example.org/twice.png"))
        let image = await loader.image(at: url), again = await loader.image(at: url)
        XCTAssertEqual(image?.size.width, 400)
        XCTAssertTrue(again === image)
        // In another size it is another one.
        Server.data = Self.png(1_000, 1_000)
        let small = await PictureSize.$wanted.withValue(.cover) { await loader.image(at: url) }
        XCTAssertEqual(small?.size.width, 360)
    }

    /// The daemon sends it once, and then only says that it is still the same.
    func testAPhotoOfTheDaemonIsKeptByItsEtag() async throws {
        func worked() -> UInt64 { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) }
        let photo = Self.png(6_000, 4_500), text = photo.base64EncodedString()
        let before = worked()
        XCTAssertNotNil(CardImageLoader.decode(photo, as: .hero))
        let decoding = worked() - before
        let loader = Self.loader(cache: Kept()), url = try XCTUnwrap(URL(string: "stored:/7/r/soup"))
        var asked: [String?] = [], reply: AnyCodable? = ["outcome": "sent", "etag": "one", "mime": "image/png", "dataBase64": .string(text)]
        func picture() async -> NSImage? {
            await loader.stored(at: url) {
                asked.append($0)
                guard let reply else { throw CancellationError() }
                return reply
            }
        }
        let start = worked(), first = await picture()
        XCTAssertLessThan(worked() - start, decoding / 2, "it takes \(decoding) ns")
        XCTAssertEqual(first?.size.width, 1_456)
        reply = ["outcome": "unchanged", "etag": "one"]
        let second = await picture()
        XCTAssertTrue(second === first)
        reply = nil
        let offline = await picture()
        XCTAssertTrue(offline === first, "a lost connection takes nothing away")
        reply = ["outcome": "sent", "etag": "two", "mime": "image/png", "dataBase64": .string(Self.png(400, 200).base64EncodedString())]
        let other = await picture()
        XCTAssertEqual(other?.size.width, 400)
        reply = ["outcome": "missing"]
        let missing = await picture()
        XCTAssertNil(missing)
        for reason: AnyCodable in [["outcome": "sent", "dataBase64": "no picture"], ["outcome": "later"], [:]] {
            reply = reason
            let none = await picture()
            XCTAssertNil(none)
        }
        XCTAssertEqual(asked, [nil, "one", "one", "one", "two", nil, nil, nil])
    }

    /// There is room for the photo until it is there, and none if it cannot be had. Then the card is as
    /// high as one that never had a photo, also when it is scrolled back.
    func testARecipeWhosePhotoIsMissingIsOneWithout() async throws {
        func recipe(_ cover: [String: AnyCodable], stored: String? = nil) throws -> Card {
            let cover = cover.merging(["type": "cover", "over": "Soup", "title": "Pumpkin soup", "figures": [["label": "Time", "value": "40"]]]) { a, _ in a }
            var card = try XCTUnwrap(Card(view: ["title": "Pumpkin soup", "state": "active", "children": [.object(cover), ["type": "text", "text": "Cook it."]]]))
            card.stored = stored
            return card
        }
        let without = try recipe([:]), address = "stored:/7/r/missing"
        for (card, photo) in [(try recipe(["stored": true], stored: address), address), (try recipe(["url": "https://example.org/404.png"]), "https://example.org/404.png")] {
            var answer: CheckedContinuation<NSImage?, Never>?
            // Each time as if the conversation was opened again, or in the prompt beside the window.
            func host() -> CardHostView {
                let view = CardHostView(input: CardInput(), copy: copy, code: CodeColors(), image: { _ in await withCheckedContinuation { answer = $0 } }, perform: { _ in .accepted })
                view.show(card, abilities: CardAbilities(), accent: .blue)
                return view
            }
            let bare = CardHostView(input: CardInput(), copy: copy, code: CodeColors(), image: { _ in nil }, perform: { _ in .accepted })
            bare.show(without, abilities: CardAbilities(), accent: .blue)
            let low = bare.height(forWidth: 720)
            let view = host(), high = view.height(forWidth: 720)
            XCTAssertGreaterThan(high, low + 150)
            view.onHeight = { view.frame.size.height = $0 }
            view.frame = NSRect(x: 0, y: 0, width: 720, height: high)
            outside.addSubview(view)
            await until("it is asked for") { answer != nil }
            XCTAssertEqual(view.frame.height, high)
            answer.take()?.resume(returning: nil)
            await until("the room is gone") { view.frame.height == low }
            view.removeFromSuperview()

            let again = host()
            XCTAssertEqual(again.height(forWidth: 720), low)
            again.onHeight = { again.frame.size.height = $0 }
            again.frame = NSRect(x: 0, y: 0, width: 720, height: low)
            outside.addSubview(again)
            await until("it is asked for again") { answer != nil }
            XCTAssertEqual(again.frame.height, low)
            let image = NSImage(size: NSSize(width: 10, height: 10), flipped: false) { NSColor.red.setFill(); $0.fill(); return true }
            answer.take()?.resume(returning: image)
            await until("the photo is there") { again.frame.height == high }
            XCTAssertNotNil(CardPicture(known: photo, .head)?.image)
            again.removeFromSuperview()
        }
    }

    private static func loader(cache: NSCache<NSString, NSImage> = NSCache(), photos: CardImageLoader.Photos? = nil) -> CardImageLoader {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [Server.self]
        return CardImageLoader(configuration, cache: cache, photos: photos ?? CardImageLoader.Photos(cache: cache))
    }

    /// The window has one loader and the prompt another.
    func testAPhotoOfTheDaemonIsLoadedOnceForTwo() async throws {
        let photos = CardImageLoader.Photos(cache: Kept()), url = try XCTUnwrap(URL(string: "stored:/7/r/both"))
        let window = Self.loader(photos: photos), prompt = Self.loader(photos: photos)
        let reply: AnyCodable = ["outcome": "sent", "etag": "one", "dataBase64": .string(Self.png(400, 200).base64EncodedString())]
        var asked: [String?] = [], answer: CheckedContinuation<Void, Never>?
        let both = [window, prompt].map { loader in
            Task { @MainActor in
                await loader.stored(at: url) {
                    asked.append($0)
                    await withCheckedContinuation { answer = $0 }
                    return reply
                }
            }
        }
        await until("it is asked for") { answer != nil }
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(asked, [nil])
        answer.take()?.resume()
        let first = await both[0].value, second = await both[1].value
        XCTAssertNotNil(first)
        XCTAssertTrue(first === second)
    }

    func testACardThatIsScrolledBackHasItsPictureAtOnce() async throws {
        let url = "https://example.org/again.png"
        let image = NSImage(size: NSSize(width: 10, height: 10), flipped: false) { NSColor.red.setFill(); $0.fill(); return true }
        XCTAssertNil(CardPicture(known: url, .hero))
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "image", "url": .string(url), "alt": "a", "aspect": "wide"],
        ]]))
        let view = CardHostView(input: CardInput(), copy: copy, code: CodeColors(), image: { _ in image }, perform: { _ in .accepted })
        view.show(card, abilities: CardAbilities(), accent: .blue)
        view.frame = NSRect(x: 0, y: 0, width: 340, height: 300)
        outside.addSubview(view)
        await until("it is known") { CardPicture(known: url, .hero)?.color != nil }
        let isDark = view.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        await until("its light is known") { CardLight.known(url, isDark: isDark) != nil }
        XCTAssertNil(CardLight.known(url, isDark: !isDark))
        view.removeFromSuperview()
        XCTAssertTrue(CardPicture(known: url, .hero)?.image === image)
        // The color stays when nobody has the picture any more.
        XCTAssertNil(CardPicture(known: url, .cover)?.image)
        XCTAssertEqual(CardPicture(known: url, .cover)?.color, HueAndSaturation(hue: 0, saturation: 1))
    }
}
