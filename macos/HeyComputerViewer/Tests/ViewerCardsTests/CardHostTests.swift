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
        for fixture in [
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
        for (fixture, card) in weather + [("long", long)] {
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
        for fixture in ["expand/weather_rain_week", "expand/recipe_negroni", "expand/hue_rooms", "expand/distill_diff", "expand/tasks_journal"] {
            let view = host(try card(fixture))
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
        func template(_ url: AnyCodable?) throws -> Card {
            let cover: [String: AnyCodable] = ["type": "cover", "scene": "citrus", "title": .string(label + "a"), "over": words(80), "note": words(120)]
            return try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
                .object(cover.merging(url.map { ["url": $0] } ?? [:]) { $1 }),
                ["type": "course", "current": 0, "amount_label": words(120), "extra_label": words(120), "points": [
                    ["label": "Today", "high": 7, "amount": 5, "amount_text": "5", "extra": "4"], ["label": "Tue", "high": 8],
                ]],
                choice("short", ["Keep", "Replace"]),
            ]]))
        }
        let photo = try template("https://example.org/a.png"), scene = try template(nil)
        XCTAssertEqual([photo.cover?.url != nil, scene.cover?.url != nil], [true, false])
        for card in [longest, try card("authored/long_texts"), photo, scene] {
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
            for most in [58, 44] as [CGFloat] {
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
        for url in ["scene:../copy.json", "scene:lava", "scene:"] {
            let image = await loader.image(at: try XCTUnwrap(URL(string: url)))
            XCTAssertNil(image, url)
        }
    }

    /// The server of a photo can be slow, or never answer.
    func testASceneIsThereUntilThePhotoIs() async throws {
        let card = try XCTUnwrap(Card(view: ["title": "a", "state": "active", "children": [
            ["type": "cover", "url": "https://example.org/slow.png", "scene": "herb", "title": "Pesto"],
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
            ["type": "cover", "url": "https://example.org/gone.png", "scene": "citrus", "title": "Negroni"],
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
        await until("both are asked for") { asked == ["scene:citrus", "https://example.org/gone.png"] }
        XCTAssertNotNil(CardPicture(known: "scene:citrus", .head)?.image)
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

    func testAPictureIsNotDecodedOnTheMainThread() async throws {
        Server.data = Self.png(9_000, 7_000)
        let clock = ContinuousClock()
        let decoding = clock.measure { _ = CardImageLoader.decode(Server.data, as: .hero) }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [Server.self]
        let loader = CardImageLoader(configuration)
        var longest = Duration.zero
        let beat = Task {
            var last = clock.now
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(2))
                longest = max(longest, clock.now - last)
                last = clock.now
            }
        }
        let url = try XCTUnwrap(URL(string: "https://example.org/large.png"))
        let image = await loader.image(at: url)
        beat.cancel()
        XCTAssertEqual(image?.size.width, 1_456)
        XCTAssertLessThan(longest, decoding / 2, "it takes \(decoding)")
        // It is there at once now, and in another size it is another one.
        let again = await loader.image(at: url)
        XCTAssertTrue(again === image)
        let small = await PictureSize.$wanted.withValue(.cover) { await loader.image(at: url) }
        XCTAssertEqual(small?.size.width, 463)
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
