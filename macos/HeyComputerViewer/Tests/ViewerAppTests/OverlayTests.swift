import AppKit
@testable import HeyComputerViewer
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
import XCTest

/// The prompt that floats over other apps, with cards in its answers: a daemon, the real bridge and
/// the view of the overlay at its size, in a window that nobody sees.
///
/// `HC_OVERLAY_PICTURES=<folder>` also draws it.
@MainActor
final class OverlayTests: XCTestCase {
    private var daemon: ScratchDaemon!
    private var window: NSWindow?
    private var state: AppState!
    private let presentation = PromptPresentation()
    private var view: ConversationView { state.conversation.view }

    /// As `PromptPanel`, but far away.
    private final class FarPanel: NSPanel {
        override var screen: NSScreen? { NSScreen.screens.first }
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var canBecomeKey: Bool { true }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    private static func card(_ id: String, _ fixture: String, without: [String] = []) throws -> [String: Any] {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../tests/fixtures/widgets/\(fixture).json").standardizedFileURL
        let all = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])
        var arguments = try XCTUnwrap(all["input"] as? [String: Any])
        arguments["id"] = id
        arguments["data"] = (arguments["data"] as? [String: Any])?.filter { !without.contains($0.key) }
        return ["permission": ["server": "mcp-ui", "command": "show_widget", "arguments": arguments]]
    }

    private static let words = "The ferry to the island leaves from the **north quay** at nine. It takes the long way when the wind is from the west, and nobody minds.\n\n"

    private static func script() throws -> [String: Any] {
        let plan = try card("plan", "expand/day_plan")
        let tasks = try card("plan", "expand/day_plan", without: ["calendarBlocks", "checkins", "dailyNote", "preDailySync", "replyNudges"])
        let weather = try card("weather", "expand/weather_rain_week"), recipe = try card("recipe", "expand/recipe_negroni")
        let agenda = try card("agenda", "expand/calendar_agenda"), room = try card("room", "expand/hue_rooms")
        return ["turns": [
            ["match": "what is today", "steps": [["sleep_ms": 300], plan]],
            ["match": "the weather", "steps": [["chunk": words], weather]],
            ["match": "a drink", "steps": [["chunk": words], recipe]],
            ["match": "only the tasks", "steps": [["sleep_ms": 300], tasks]],
            ["match": "#1 [done", "match_raw": true, "steps": [
                ["mcp_threads": ["tool": "attach_to_thread", "arguments": ["conversation_id": 1, "caller_turn_id": "$TURN_ID"]]],
                ["chunk": "never seen"],
            ]],
            ["match": "a bit brighter", "steps": [["chunk": "Brighter now. "], ["sleep_ms": 300], room, ["sleep_ms": 300], ["chunk": "Done."]]],
            ["match": "with a slot", "steps": [
                ["chunk": words], ["sleep_ms": 300], agenda, ["chunk": "Here it is:\n\n::widget[agenda]\n\n"], ["sleep_ms": 300], ["chunk": "Enjoy."],
            ]],
            ["match": "without a slot", "steps": [["chunk": words], ["sleep_ms": 300], agenda]],
            ["match": "only a card", "steps": [["sleep_ms": 300], room]],
            ["match": "card first", "steps": [room, ["sleep_ms": 600], ["chunk": words], ["sleep_ms": 300], ["chunk": words]]],
            ["match": "one after the other", "steps": [
                ["chunk": words], agenda, ["sleep_ms": 200], ["chunk": "Here it is:\n\n::widget[agenda]\n\n" + words], ["sleep_ms": 200],
                room, ["chunk": "::widget[room]\n\n"],
            ]],
            ["match": "a long answer", "steps": [["chunk": "# The ferry\n\n" + String(repeating: words, count: 14)]]],
            ["match": "and then", "steps": [["chunk": "The follow-up. "], ["sleep_ms": 200], room]],
            ["match": "Propose a schedule", "steps": [["chunk": "Move the dentist."]]],
        ], "default": ["echo"]]
    }

    override func setUp() async throws {
        daemon = try ScratchDaemon(script: Self.script())
        try await daemon.start()
    }

    override func tearDown() async throws {
        window?.close()
        await state?.bridge.stop()
        if let daemon {
            await daemon.stop()
            daemon.remove()
        }
    }

    private func launch(isDark: Bool = false, isPrompt: Bool = true, isOpen: Bool = true, showsWindow: Bool = false) async {
        NSApplication.shared.setActivationPolicy(.prohibited)
        window?.close()
        await state?.bridge.stop()
        state = AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ), isPrompt: isPrompt)
        view.pool.onCreate = { page in
            let selector = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
            guard page.responds(to: selector), let method = page.method(for: selector) else { return }
            unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector, Bool) -> Void).self)(page, selector, false)
        }
        await state.boot()
        state.themeManager.syncSystemColorScheme(isDark ? .dark : .light)
        presentation.isOpen = isOpen
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        // A screen of 1440 × 900.
        let size = NSSize(width: PromptView.width + 2 * PromptView.margin, height: 860)
        let window = FarPanel(
            contentRect: NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: size),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.isOpaque = false
        window.backgroundColor = .clear
        window.hasShadow = false
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        let root = showsWindow
            ? AnyView(MainSplitView(appState: state).background(FlexokiPalette.paperBackground(isDark: isDark)))
            : AnyView(PromptView(appState: state, presentation: presentation).background { Self.behind(isDark) })
        let host = NSHostingView(rootView: root)
        host.sizingOptions = []
        window.contentView = host
        if isOpen { window.orderBack(nil) }
        self.window = window
        try? await Task.sleep(for: .milliseconds(500))
    }

    /// An app below, to see what the glass makes of it.
    private static func behind(_ isDark: Bool) -> some View {
        ZStack {
            LinearGradient(
                colors: isDark ? [.indigo.mix(with: .black, by: 0.6), .teal.mix(with: .black, by: 0.7)] : [.orange.mix(with: .white, by: 0.6), .cyan.mix(with: .white, by: 0.6)],
                startPoint: .topLeading, endPoint: .bottomTrailing
            )
            Text(String(repeating: "What another app shows below. ", count: 120)).font(.system(size: 13)).foregroundStyle(isDark ? .white : .black)
        }
    }

    private func draw(_ name: String) throws {
        guard let path = ProcessInfo.processInfo.environment["HC_OVERLAY_PICTURES"], let window else { return }
        typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        let symbol = try XCTUnwrap(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage"))
        let image = unsafeBitCast(symbol, to: Create.self)(.null, 1 << 3, UInt32(window.windowNumber), 1 | 1 << 3)?.takeRetainedValue()
        let folder = URL(fileURLWithPath: path)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try XCTUnwrap(NSBitmapImageRep(cgImage: XCTUnwrap(image)).representation(using: .png, properties: [:]))
            .write(to: folder.appendingPathComponent("\(name).png"))
    }

    private var turns: [ConversationTurn] {
        state.conversation.state.items.compactMap { if case .turn(let turn) = $0 { turn } else { nil } }
    }

    private func cards(in view: NSView? = nil) -> [CardSegment] {
        let view = view ?? self.view
        return (view as? CardSegment).map { [$0] } ?? view.subviews.flatMap { cards(in: $0) }
    }

    /// As `PromptController` does it, which only knows real screens.
    private func openOverlay() {
        if !presentation.isOpen || state.hasThread { state.leaveThread() }
        presentation.isOpen = true
        window?.orderBack(nil)
    }

    private func closeOverlay() async {
        presentation.isOpen = false
        try? await Task.sleep(for: .seconds(PromptPresentation.fade))
        window?.orderOut(nil)
        state.leaveThread()
    }

    private func ask(_ text: String) async {
        state.composerText = text
        await state.sendPrompt()
    }

    private func until(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ isTrue: () -> Bool) async throws {
        let end = Date(timeIntervalSinceNow: 15)
        while Date.now < end {
            if isTrue() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("not in time: \(what)", file: file, line: line)
        throw CancellationError()
    }

    /// The last turn is over and its card is there, in sight and as high as it says.
    private func untilShown(_ count: Int, file: StaticString = #filePath, line: UInt = #line) async throws {
        try await until("\(count) turns are done", file: file, line: line) {
            self.turns.count == count && self.turns.allSatisfy { $0.turn.status == "completed" } && !self.state.isStreaming
        }
        try await until("their pages have painted", file: file, line: line) { self.view.blank == 0 }
        let card = try XCTUnwrap(cards().last, "no card", file: file, line: line)
        XCTAssertEqual(turns.last?.turn.widgets.count, 1, file: file, line: line)
        XCTAssertGreaterThan(card.frame.height, 200, file: file, line: line)
        XCTAssertNotNil(card.window, file: file, line: line)
        XCTAssertFalse(card.isHiddenOrHasHiddenAncestor, file: file, line: line)
        XCTAssertTrue(card.frame.intersects(view.scrollView.documentVisibleRect), file: file, line: line)
        XCTAssertEqual(state.pageHeight, view.contentHeight, file: file, line: line)
    }

    /// Opened again for each, as with the hotkey.
    func testAnswersHaveTheirCards() async throws {
        for isDark in [false, true] {
            await launch(isDark: isDark, isOpen: false)
            for text in ["with a slot", "without a slot", "only a card", "card first"] {
                openOverlay()
                XCTAssertFalse(state.hasThread)
                await ask(text)
                try await untilShown(1)
                try await Task.sleep(for: .milliseconds(500))
                try draw("\(text)-\(isDark ? "dark" : "light")")
                await ask("and then")
                try await untilShown(2)
                await closeOverlay()
            }
        }
    }

    // MARK: Changes on a card

    /// Another day is only looked at, another number of glasses is said. Neither moves the page.
    func testACardWithACover() async throws {
        for (isDark, showsWindow) in [(false, false), (true, false), (false, true), (true, true)] {
            let name = "\(showsWindow ? "window" : "prompt")-\(isDark ? "dark" : "light")"
            await launch(isDark: isDark, isPrompt: !showsWindow, showsWindow: showsWindow)
            await ask("the weather")
            try await until("its card is there") { self.cards().first?.window != nil && !self.state.isStreaming && self.view.blank == 0 }
            let segment = try XCTUnwrap(cards().first), card = try XCTUnwrap(segment.host.model.card), input = segment.host.root.input
            XCTAssertNotNil(card.cover?.scene)
            try await Task.sleep(for: .milliseconds(600))
            try draw("\(name)-weather")
            guard case .course(let course)? = card.children.dropFirst().first else { return XCTFail("no course") }
            let frame = segment.frame, seen = view.scrollView.documentVisibleRect
            // In the row of the symbols, wherever that is: from the end up, as all below is always as high.
            let columns = Columns(count: course.points.count, width: segment.bounds.width - 2 * CardMetrics.padding)
            let spot = NSPoint(x: CardMetrics.padding + columns.x(4), y: segment.bounds.height - 260)
            try click(at: segment.convert(spot, to: nil))
            try await until("the day is chosen") { input.marked(in: course, of: card) == 4 }
            try await Task.sleep(for: .milliseconds(600))
            try draw("\(name)-weather-day")
            XCTAssertEqual(segment.frame, frame, name)
            XCTAssertEqual(view.scrollView.documentVisibleRect, seen, name)
            XCTAssertEqual(state.cardChanges, [], name)

            await ask("a drink")
            try await until("its card is there") {
                self.turns.count == 2 && !self.state.isStreaming && self.view.blank == 0
                    && self.cards().contains { $0.host.model.card?.title == "Negroni" }
            }
            let recipe = try XCTUnwrap(cards().first { $0.host.model.card?.title == "Negroni" }?.host), glasses = try XCTUnwrap(recipe.model.card)
            var stepper: CardNode?
            glasses.walk { if case .stepper = $0 { stepper = $0 } }
            recipe.root.input.set(.level(4), of: try XCTUnwrap(stepper), in: glasses)
            try await Task.sleep(for: .milliseconds(600))
            XCTAssertEqual(state.cardChanges.count, 1, name)
            XCTAssertTrue(state.cardChanges[0].hasSuffix(": 4 Gläser"), state.cardChanges[0])
            XCTAssertEqual(recipe.frame.height, recipe.height(forWidth: recipe.frame.width), accuracy: 1, name)
            try draw("\(name)-recipe")
        }
    }

    private func textView() -> NSTextView? {
        func find(_ view: NSView) -> NSTextView? {
            if let view = view as? NSTextView, view.isEditable { return view }
            return view.subviews.lazy.compactMap(find).first
        }
        return window?.contentView.flatMap(find)
    }

    /// The frame in the window of the line to type in.
    private func editor() throws -> NSRect {
        let editor = try XCTUnwrap(textView()?.enclosingScrollView)
        return editor.convert(editor.bounds, to: nil)
    }

    /// Above the line to type in, beginning where that begins.
    private func click(aboveEditor up: CGFloat, right: CGFloat) throws {
        let editor = try editor()
        try click(at: NSPoint(x: editor.minX + right, y: editor.maxY + up))
    }

    /// In the window.
    private func click(at point: NSPoint) throws {
        let window = try XCTUnwrap(window)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            window.sendEvent(try XCTUnwrap(NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )))
        }
    }

    private func set(_ name: String, _ isOn: Bool) throws {
        let turn = try XCTUnwrap(turns.last?.turn)
        let card = try XCTUnwrap(turn.widgets.last?.card)
        var control: CardNode?
        card.walk { if $0.name == name { control = $0 } }
        state.conversation.cards.inputs.input(of: CardKey(turn: .id(try XCTUnwrap(turn.turnId)), card: "plan"))
            .set(.tick(isOn), of: try XCTUnwrap(control), in: card)
    }

    private func cardTop() throws -> CGFloat {
        let card = try XCTUnwrap(cards().first)
        return card.convert(card.bounds, to: nil).maxY
    }

    /// What the daemon has of the last turn.
    private func lastPrompt() async throws -> String? {
        let turn = try XCTUnwrap(state.lastTurnId)
        return try await state.bridge.send(command: "load_thread", fields: ["turn_id": .uint(turn)], as: ViewerThread.self).turns.last?.prompt
    }

    /// In the prompt and in the window: tick, look, write, send.
    func testATickGoesAlongWithATypedMessage() async throws {
        for (isDark, showsWindow) in [(false, false), (true, false), (false, true), (true, true)] {
            let name = "\(showsWindow ? "window" : "prompt")-\(isDark ? "dark" : "light")"
            await launch(isDark: isDark, isPrompt: !showsWindow, showsWindow: showsWindow)
            await ask("what is today")
            try await until("its card is there") { self.cards().first?.window != nil && !self.state.isStreaming }
            try await Task.sleep(for: .milliseconds(600))
            let before = try cardTop()

            try set("task.0", false)
            try await Task.sleep(for: .milliseconds(600))
            XCTAssertEqual(state.cardChanges, ["✗ Review the exporter fix"], name)
            // The next row to tick is where it was.
            XCTAssertEqual(try cardTop(), before, accuracy: 0.5, name)
            try draw("\(name)-one")
            for row in ["task.1", "block.1"] { try set(row, true) }
            state.composerText = "And lunch at one, please."
            try await Task.sleep(for: .milliseconds(600))
            try draw("\(name)-closed")
            try click(aboveEditor: 20, right: 40)
            try await Task.sleep(for: .milliseconds(600))
            XCTAssertEqual(try cardTop(), before, accuracy: 0.5, name)
            try draw("\(name)-open")
            if !showsWindow {
                // Many lines scroll: the answer still has its room.
                let height = view.frame.height
                let others = ["nudge.0", "nudge.1", "nudge.2", "block.0", "checkin.0", "checkin.1"]
                let card = try XCTUnwrap(turns.last?.turn.widgets.last?.card), was = card.initialValues
                for other in others { try set(other, was[other] == .tick(false)) }
                XCTAssertGreaterThan(state.cardChanges.count, 6)
                try await Task.sleep(for: .milliseconds(600))
                XCTAssertEqual(height - view.frame.height, 91 - 42, accuracy: 4, name)
                try draw("\(name)-many")
                for other in others { try set(other, was[other] == .tick(true)) }
            }

            await state.sendPrompt()
            try await until("it is answered") { self.turns.count == 2 && !self.state.isStreaming }
            let sent = "And lunch at one, please.\n\nChanges on the card:\n✗ Review the exporter fix\n✓ Confirm the delivery date\n✓ Run"
            XCTAssertEqual(turns.last?.turn.prompt, sent, name)
            let received = try await lastPrompt()
            XCTAssertEqual(received, sent, name)
            XCTAssertEqual(state.cardChanges, [], name)
            await ask("Thanks")
            try await until("it is answered") { self.turns.count == 3 && !self.state.isStreaming }
            let next = try await lastPrompt()
            XCTAssertEqual(next, "Thanks", name)
        }
    }

    /// Only the chip leaves the answer where it is.
    func testWhatIsTypedBelowTheChipMovesTheAnswerAsWithoutIt() async throws {
        for showsWindow in [false, true] {
            await launch(isPrompt: !showsWindow, showsWindow: showsWindow)
            await ask("what is today")
            try await until("its card is there") { self.cards().first?.window != nil && !self.state.isStreaming }
            // Until then, heights still come.
            try await Task.sleep(for: .milliseconds(2_200))
            let clip = view.scrollView.contentView
            func hidden() -> CGFloat { view.scrollView.documentView!.frame.height - clip.bounds.maxY }
            func type(_ text: String) async throws -> CGFloat {
                state.composerText = text
                try await Task.sleep(for: .milliseconds(600))
                return hidden()
            }
            func toTheEnd() {
                clip.scroll(to: NSPoint(x: 0, y: clip.bounds.minY + hidden()))
                view.scrollView.reflectScrolledClipView(clip)
            }
            let lines = "1\n2\n3\n4\n5"
            toTheEnd()
            let plain = try await type(lines)
            _ = try await type("")
            toTheEnd()
            XCTAssertEqual(hidden(), 0, accuracy: 1)
            try set("task.0", false)
            try await Task.sleep(for: .milliseconds(600))
            let ticked = hidden()
            let typed = try await type(lines)
            XCTAssertEqual(ticked, 30, accuracy: 1)
            // The prompt never follows what is typed: it has less room, and its page stays.
            XCTAssertEqual(plain, showsWindow ? 0 : 70, accuracy: 4)
            XCTAssertEqual(typed, showsWindow ? 0 : plain + ticked, accuracy: 1)
            _ = try await type("")
            try set("task.0", true)
        }
    }

    /// Where there is room, the prompt grows only down by it.
    func testTheComposerGrowsDownWithWhatGoesAlong() async throws {
        await launch()
        await ask("only the tasks")
        try await untilShown(1)
        try await Task.sleep(for: .milliseconds(600))
        let lines = "1\n2\n3"
        state.composerText = lines
        try await Task.sleep(for: .milliseconds(600))
        let typedTop = try cardTop()
        state.composerText = ""
        try await Task.sleep(for: .milliseconds(600))
        let top = try cardTop(), plain = try editor().maxY
        XCTAssertGreaterThan(typedTop, top + 5, "in the middle")
        try set("task.0", false)
        XCTAssertEqual(state.cardChanges, ["✗ Review the exporter fix"])
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(try cardTop(), top, accuracy: 0.5)
        // What is typed below the chip counts as without it.
        state.composerText = lines
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(try cardTop(), typedTop, accuracy: 0.5)
        state.composerText = ""
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(try cardTop(), top, accuracy: 0.5)
        let closed = try editor().maxY
        // The chip and the gap below it.
        XCTAssertEqual(plain - closed, 30, accuracy: 4)
        try click(aboveEditor: 20, right: 40)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(try cardTop(), top, accuracy: 0.5)
        XCTAssertEqual(closed - (try editor().maxY), 20, accuracy: 4)
        try draw("prompt-short-open")
        // The cross at its end, which is as far away as the words are long.
        for right in stride(from: 170, through: 220, by: 5) where !state.cardChanges.isEmpty { try click(aboveEditor: 41, right: CGFloat(right)) }
        XCTAssertEqual(state.cardChanges, [])
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(try editor().maxY, plain, accuracy: 0.5)
        XCTAssertEqual(try cardTop(), top, accuracy: 0.5)
        await ask("Hello")
        try await until("it is answered") { self.turns.count == 2 && !self.state.isStreaming }
        XCTAssertEqual(turns.last?.turn.prompt, "Hello")
    }

    private var glass: [NSRect] {
        view.sheetViews.map { $0.frame.offsetBy(dx: 0, dy: -view.scrollView.documentVisibleRect.minY) }
    }

    func testTextAndCardsAreSheetsBesideEachOther() async throws {
        for isDark in [false, true] {
            let name = isDark ? "dark" : "light"
            await launch(isDark: isDark)
            await ask("one after the other")
            try await until("both cards are there") { self.view.sheets.map(\.isCard) == [false, true, false, true, false] && !self.state.isStreaming }
            try await until("their pages have painted") { self.view.blank == 0 }
            XCTAssertEqual(state.pageHeight, view.sheets.last.map { $0.top + $0.height })
            for (above, below) in zip(view.sheets, view.sheets.dropFirst()) {
                XCTAssertEqual(below.top - above.top - above.height, 10, accuracy: 0.01)
            }
            for card in cards() { XCTAssertEqual(card.frame.width, view.sheetViews[0].frame.width) }
            try await Task.sleep(for: .milliseconds(500))
            try draw("text-card-text-card-end-\(name)")
            view.scroll(to: .y(0))
            try await until("the top has painted") { self.view.blank == 0 }
            try await Task.sleep(for: .milliseconds(300))
            try draw("text-card-text-card-top-\(name)")
            view.scroll(to: .y(view.sheets[1].top + 120))
            try await Task.sleep(for: .milliseconds(300))
            try draw("text-card-text-card-cut-\(name)")

            openOverlay()
            await ask("a long answer")
            try await until("it is there") { self.turns.last?.turn.status == "completed" && !self.state.isStreaming && self.view.blank == 0 }
            let limit = view.bounds.height
            XCTAssertGreaterThan(view.contentHeight, limit + 200)
            view.scroll(to: .y(150))
            // The glass goes on over both edges: no corner of it is in sight.
            XCTAssertEqual(glass, [NSRect(x: 0, y: -60, width: 640, height: limit + 120)])
            try await until("it has painted") { self.view.blank == 0 }
            try await Task.sleep(for: .milliseconds(300))
            try draw("long-scrolled-\(name)")
        }
    }

    func testItGrowsUpToo() {
        XCTAssertEqual(PromptView.width, 755)
        XCTAssertEqual(PromptView.top(of: 80, in: 860), 154, "as high as the picker")
        XCTAssertEqual(PromptView.top(of: 500, in: 860), 154)
        XCTAssertEqual(PromptView.top(of: 640, in: 860), 110, "in the middle")
        XCTAssertEqual(PromptView.top(of: 780, in: 860), PromptView.margin)
        XCTAssertEqual(PromptView.top(of: 900, in: 860), PromptView.margin)
    }

    func testACardThatIsAskedForWithAFile() async throws {
        await launch()
        let file = daemon.folder.appendingPathComponent("note.txt")
        try "a note".write(to: file, atomically: true, encoding: .utf8)
        state.attachments = [try XCTUnwrap(ComposerAttachment(fileURL: file))]
        await ask("with a slot")
        try await untilShown(1)
    }

    /// Only the prompt lets Computer move a request to the conversation that it goes on with.
    func testACardInAnAnswerThatMovesToAnotherConversation() async throws {
        await launch()
        await ask("without a slot")
        try await untilShown(1)
        let first = try XCTUnwrap(turns.first?.turn.turnId)
        openOverlay()
        await ask("a bit brighter")
        try await untilShown(1)
        let moved = try XCTUnwrap(turns.first?.turn)
        XCTAssertEqual(moved.conversationId, first)
        XCTAssertNotEqual(moved.turnId, first)
        XCTAssertEqual(moved.markdown, "Brighter now. Done.")
        XCTAssertEqual(state.selectedTurnId, moved.turnId)
    }

    func testWhatTheButtonsOfACardDo() async throws {
        await launch()
        await ask("with a slot")
        try await untilShown(1)
        let turn = turns[0].turn
        let card = turn.widgets[0]
        var button: CardNode?
        card.card?.walk { node in
            if button == nil, case .prompt? = node.action { button = node }
        }
        let node = try XCTUnwrap(button)
        let context = state.conversation.cards
        // Into the composer of the overlay, after what is there.
        state.composerText = "Please"
        _ = await context.perform(
            CardRequest(control: "", action: .compose("add a walk", hint: nil), values: [:], rev: card.rev), on: card, turn: turn.turnId
        )
        try await until("it is in the composer") { self.state.composerText == "Please\n\nadd a walk" }
        // A shopping list has a line for each thing. All of it is there, and what has no room scrolls.
        let list = "Put these on the list:\n" + (1...14).map { "- \($0) apples" }.joined(separator: "\n") + "\n(end of the list)"
        state.composerText = ""
        _ = await context.perform(
            CardRequest(control: "", action: .compose(list, hint: nil), values: [:], rev: card.rev), on: card, turn: turn.turnId
        )
        try await until("the list is in the composer") { self.state.composerText == list }
        try await Task.sleep(for: .milliseconds(400))
        let field = try XCTUnwrap(textView()), scroller = try XCTUnwrap(field.enclosingScrollView)
        XCTAssertEqual(field.string, list)
        XCTAssertEqual(scroller.frame.height, 160, accuracy: 1)
        XCTAssertGreaterThan(field.frame.height, scroller.contentView.bounds.height + 60)
        field.scrollToEndOfDocument(nil)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(scroller.documentVisibleRect.maxY, field.frame.maxY, accuracy: 1)
        try draw("shopping-list")
        state.composerText = ""
        // As a message of the conversation on it.
        _ = await context.perform(
            CardRequest(control: node.name ?? "", action: try XCTUnwrap(node.action), values: [:], rev: card.rev), on: card, turn: turn.turnId
        )
        try await until("the message is answered") { self.turns.count == 2 && self.turns[1].turn.status == "completed" }
        XCTAssertEqual(turns[1].turn.conversationId, turn.conversationId)
        XCTAssertTrue(presentation.isOpen)
        XCTAssertEqual(cards().count, 1)
    }

    /// The window finds the card by the turn that the overlay hands over.
    func testTheWindowOpensTheThreadWithItsCard() async throws {
        await launch()
        await ask("only a card")
        try await untilShown(1)
        let turn = try XCTUnwrap(state.selectedTurnId)
        await launch(isPrompt: false)
        await state.selectTurn(turn)
        try await until("the thread is there") { self.turns.last?.turn.widgets.first?.card != nil }
    }
}

final class OverlayFocusTests: XCTestCase {
    private final class Panel: NSPanel {
        var picture: NSWindow?
        override var attachedSheet: NSWindow? { picture }
    }

    /// SwiftUI shows the whole of a picture as a sheet, which has the keyboard then.
    @MainActor
    func testAPictureOfACardLeavesTheOverlayOpen() {
        let panel = Panel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        XCTAssertFalse(PromptController.hasFocus(panel))
        panel.picture = NSWindow(contentRect: .zero, styleMask: .borderless, backing: .buffered, defer: true)
        panel.picture?.isReleasedWhenClosed = false
        XCTAssertTrue(PromptController.hasFocus(panel))
    }
}
