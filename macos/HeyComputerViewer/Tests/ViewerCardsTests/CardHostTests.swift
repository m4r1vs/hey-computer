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
        let view = CardHostView(input: input, copy: SharedCopy.fallback.card, image: { _ in nil }) { [self] request in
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
        for fixture in ["expand/day_plan", "expand/album_of_the_day", "expand/hue_rooms", "authored/every_element"] {
            for width in [720.0, 340.0] {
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

    func testTheWheelGoesOn() async throws {
        for fixture in ["expand/hue_rooms", "expand/distill_diff", "expand/tasks_journal"] {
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
        let view = CardHostView(input: CardInput(), copy: copy, image: { url in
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
        XCTAssertNil(CardImageLoader.decode(Data("<svg/>".utf8)))
        let big = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 3_000, pixelsHigh: 1_500, bitsPerSample: 8, samplesPerPixel: 4,
            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        )!.representation(using: .png, properties: [:])!
        XCTAssertEqual(CardImageLoader.decode(big)?.width, 1_200)
    }
}
