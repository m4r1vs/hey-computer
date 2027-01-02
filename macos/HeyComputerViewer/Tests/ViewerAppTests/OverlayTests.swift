import AppKit
@testable import HeyComputerViewer
import SwiftUI
import WebKit
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
import XCTest

/// For a prompt without the face in the menu bar.
@MainActor
final class NoMenuBar: MenuBarFace {
    var hasFace = true
    func place(on screen: NSScreen) -> CGPoint { CGPoint(x: screen.frame.midX, y: screen.frame.maxY - 12) }
}

/// The prompt that floats over other apps, with cards in its answers: a daemon, the real bridge and
/// the view of the overlay at its size, in a window that nobody sees.
///
/// `HC_OVERLAY_PICTURES=<folder>` also draws it.
@MainActor
final class OverlayTests: XCTestCase {
    private var daemon: ScratchDaemon!
    private var window: NSWindow?
    private var state: AppState!
    private var scene = PromptScene()
    private var view: ConversationView { state.conversation.view }

    /// As `PromptPanel`, but far away.
    private final class FarPanel: NSPanel {
        override var screen: NSScreen? { NSScreen.screens.first }
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var canBecomeKey: Bool { true }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    static func card(_ id: String, _ fixture: String, without: [String] = []) throws -> [String: Any] {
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
        let soup = try card("soup", "expand/recipe_vault_photo"), week = try card("week", "expand/calendar_week")
        let agenda = try card("agenda", "expand/calendar_agenda"), room = try card("room", "expand/hue_rooms")
        return ["turns": [
            ["match": "what is today", "steps": [["sleep_ms": 300], plan]],
            ["match": "the weather", "steps": [["chunk": words], weather]],
            ["match": "a drink", "steps": [["chunk": words], recipe]],
            ["match": "a soup", "steps": [["chunk": words], soup]],
            ["match": "the week", "steps": [["chunk": words], week]],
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
        closeWindow()
        await state?.bridge.stop()
        if let daemon {
            await daemon.stop()
            daemon.remove()
        }
    }

    /// Without its view, which would go on taking the keys of the next one.
    private func closeWindow() {
        window?.contentView = nil
        window?.close()
        window = nil
    }

    private func start(isDark: Bool, isPrompt: Bool) async {
        NSApplication.shared.setActivationPolicy(Self.isSeen ? .accessory : .prohibited)
        closeWindow()
        await state?.bridge.stop()
        state = AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ), isPrompt: isPrompt)
        view.pool.onCreate = Self.letItPaint
        await state.boot()
        state.themeManager.syncSystemColorScheme(isDark ? .dark : .light)
    }

    /// A page paints nothing in a window that nobody sees.
    static func letItPaint(_ page: WKWebView) {
        let selector = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
        guard page.responds(to: selector), let method = page.method(for: selector) else { return }
        unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector, Bool) -> Void).self)(page, selector, false)
    }

    private func launch(isDark: Bool = false, isPrompt: Bool = true, isOpen: Bool = true, showsWindow: Bool = false) async {
        await start(isDark: isDark, isPrompt: isPrompt)
        scene = PromptScene(isOpen: isOpen)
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
            ? AnyView(WindowView(appState: state).background(FlexokiPalette.paperBackground(isDark: isDark)))
            : AnyView(PromptView(appState: state, scene: scene).background { Self.behind(isDark) })
        let host = NSHostingView(rootView: root)
        host.sizingOptions = []
        window.contentView = host
        if isOpen { window.orderBack(nil) }
        self.window = window
        try? await Task.sleep(for: .milliseconds(500))
    }

    /// An app below, to see what the glass makes of it.
    static func behind(_ isDark: Bool) -> some View {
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
        if !scene.isOpen || state.hasThread { state.leaveThread() }
        scene.open(isQuick: true)
        window?.orderBack(nil)
    }

    private func closeOverlay() async {
        try? await Task.sleep(for: .seconds(scene.close(hasAnswer: state.hasThread)))
        window?.orderOut(nil)
        state.leaveThread()
    }

    private func ask(_ text: String) async {
        state.composerText = text
        await state.sendPrompt()
    }

    private func until(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ isTrue: () -> Bool) async throws {
        let end = Date(timeIntervalSinceNow: Self.isSeen ? 4 : 15)
        while Date.now < end {
            if isTrue() { return }
            if Self.isSeen { hearSystem() }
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

    /// Through the daemon and the real bridge, in one line of many megabytes.
    func testAPhotoFromTheVault() async throws {
        let size = 2_400, noise = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 3,
            hasAlpha: false, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: size * 3, bitsPerPixel: 24
        ))
        // It cannot be made small, and is orange on the whole.
        var state = UInt64(7)
        for index in 0..<size * size * 3 {
            state = state &* 6_364_136_223_846_793_005 &+ 1
            noise.bitmapData?[index] = UInt8([170, 90, 0][index % 3] + Int(state >> 58))
        }
        let photo = try XCTUnwrap(noise.representation(using: .jpeg, properties: [.compressionFactor: 0.97]))
        XCTAssertGreaterThan(photo.count, 3_000_000)
        let folder = daemon.folder.appendingPathComponent("vault/Pictures")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try photo.write(to: folder.appendingPathComponent("Kürbissuppe 1.jpg"))
        for (isDark, showsWindow) in [(true, false), (false, true)] {
            await launch(isDark: isDark, isPrompt: !showsWindow, showsWindow: showsWindow)
            let asked = Task { await ask("a soup") }
            // As soon as it is there, which can be before its photo is.
            try await until("its card is there") { (self.cards().first?.bounds.height ?? 0) > 100 }
            let host = try XCTUnwrap(cards().first?.host), address = try XCTUnwrap(host.model.card?.stored), height = host.bounds.height
            let wasWaiting = CardPicture(known: address, .head)?.image == nil
            await asked.value
            try await until("the answer is there") { !self.state.isStreaming && self.view.blank == 0 }
            let start = ContinuousClock.now
            try await until("the photo is there") { CardPicture(known: address, .head)?.image != nil }
            print("photo of \(photo.count) bytes after \(ContinuousClock.now - start)")
            XCTAssertEqual(CardPicture(known: address, .head)?.image?.size.width, 1_456)
            XCTAssertFalse(CardPicture.lacking.contains(address))
            print("photo was waited for: \(wasWaiting)")
            try await Task.sleep(for: .milliseconds(700))
            XCTAssertEqual(host.height(forWidth: host.bounds.width), host.bounds.height, accuracy: 1)
            XCTAssertEqual(host.bounds.height, height, accuracy: 0.5, "its room was there")
            try draw("\(showsWindow ? "window" : "prompt")-\(isDark ? "dark" : "light")-soup")
        }
    }

    /// Which day is shown is only for the eyes: nothing of it goes to Computer.
    func testADayOfAWeekIsChosen() async throws {
        for (isDark, showsWindow) in [(true, false), (false, true)] {
            await launch(isDark: isDark, isPrompt: !showsWindow, showsWindow: showsWindow)
            await ask("the week")
            try await until("its card is there") { self.cards().first?.window != nil && !self.state.isStreaming && self.view.blank == 0 }
            let segment = try XCTUnwrap(cards().first), card = try XCTUnwrap(segment.host.model.card), input = segment.host.root.input
            let own = try XCTUnwrap(card.pages?.current)
            XCTAssertEqual(input.page(of: card), own)
            let name = "\(showsWindow ? "window" : "prompt")-\(isDark ? "dark" : "light")-week"
            try await Task.sleep(for: .milliseconds(600))
            try draw(name)
            // Down the names of the days until each one was chosen. A second click goes back to all of them.
            var chosen: Set<Int> = []
            for y in stride(from: 120.0, to: 420, by: 10) where chosen.count < 7 {
                let spot = segment.convert(NSPoint(x: 40, y: y), to: nil)
                // Above the page of the window is its title, which would open the switcher.
                guard spot.y < (window?.contentView?.bounds.height ?? 0) - (showsWindow ? 60 : 0) else { continue }
                try click(at: spot)
                try await Task.sleep(for: .milliseconds(30))
                if let new = input.page(of: card), new != own { chosen.insert(new) }
            }
            XCTAssertEqual(chosen, Set(0..<7), name)
            input.choose(row: 1, of: card)
            try await Task.sleep(for: .milliseconds(400))
            XCTAssertEqual(segment.host.height(forWidth: segment.bounds.width), segment.bounds.height, accuracy: 1, name)
            XCTAssertEqual(state.cardChanges, [], name)
            XCTAssertEqual(turns.count, 1, name)
            try draw("\(name)-day")
        }
    }

    // MARK: Keys

    private static let isSeen = ProcessInfo.processInfo.environment["HC_SEEN"] != nil

    /// A window that is not seen. A panel would keep its keys from those of the window.
    private final class FarWindow: NSWindow {
        override var screen: NSScreen? { NSScreen.screens.first }
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var canBecomeKey: Bool { true }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    /// That a window is seen comes as an event, which nobody takes in a test, and without it there are no
    /// pages. What is typed meanwhile was for another app.
    private func hearSystem() {
        while let event = NSApp.nextEvent(matching: .any, until: nil, inMode: .default, dequeue: true) {
            if ![.keyDown, .keyUp].contains(event.type) { NSApp.sendEvent(event) }
        }
    }

    /// The system does not let a process that nobody has clicked on come to the front. A panel can.
    private func takeKeyboard() async throws {
        let panel = NSPanel(contentRect: NSRect(x: 40, y: 60, width: 1, height: 1), styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        panel.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        try await until("the app is in front") { NSApp.isActive }
        panel.close()
    }

    /// Through the app, as those of the keyboard, but to this window only.
    @discardableResult
    private func press(_ key: UInt16, _ character: String, _ flags: NSEvent.ModifierFlags = []) async throws -> CGFloat {
        let window = try XCTUnwrap(window)
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            NSApp.sendEvent(try XCTUnwrap(NSEvent.keyEvent(
                with: type, location: .zero, modifierFlags: key > 120 ? [.function, .numericPad] : flags,
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                characters: character, charactersIgnoringModifiers: character, isARepeat: false, keyCode: key
            )))
        }
        try await Task.sleep(for: .milliseconds(60))
        return view.scrollView.documentVisibleRect.minY
    }

    /// Tab goes to the week, the arrows choose a day, and Escape goes back one step at a time. Before and
    /// after that, all keys are for the conversation or the composer.
    ///
    /// Only a window that has the keyboard gets those that the app has no use for, so that this tries half
    /// of it. With `HC_SEEN=1` it is all of it, in a window that is seen for some seconds.
    func testAWeekAndTheKeysOfTheWindow() async throws {
        for isDark in [false, true] {
            await launch(isDark: isDark, isPrompt: false, showsWindow: true)
            var hidden = 0
            state.onWindowCommand = { if case .hide = $0 { hidden += 1 } }
            let segment = try await week()
            let old = try XCTUnwrap(window), frame = NSRect(origin: NSPoint(x: 40, y: 60), size: old.frame.size)
            let new = Self.isSeen
                ? NSWindow(contentRect: frame, styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
                : FarWindow(contentRect: old.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            new.isReleasedWhenClosed = false
            new.ignoresMouseEvents = true
            new.appearance = old.appearance
            let content = old.contentView
            old.contentView = nil
            new.contentView = content
            old.close()
            window = new
            let front = NSWorkspace.shared.frontmostApplication
            defer { if Self.isSeen { new.orderOut(nil); front?.activate() } }
            if Self.isSeen {
                try await takeKeyboard()
                new.makeKeyAndOrderFront(nil)
                try await until("it has the keyboard") { new.isKeyWindow }
            } else { new.orderBack(nil) }
            try await Task.sleep(for: .milliseconds(300))

            let name = isDark ? "dark" : "light"
            let card = try XCTUnwrap(segment.host.model.card), input = segment.host.root.input, own = try XCTUnwrap(card.pages?.current)
            XCTAssertEqual(own, 7, "it is of no day")
            var page: Int? { input.page(of: card) }
            var top: CGFloat { view.scrollView.documentVisibleRect.minY }
            new.makeFirstResponder(nil)
            var before = top
            try await press(126, "\u{F700}")
            XCTAssertEqual(top, before - 40, accuracy: 0.5, name)
            try await press(40, "k")
            try await Task.sleep(for: .milliseconds(300))
            XCTAssertLessThan(top, before - 60, name)
            XCTAssertEqual(page, own, name)

            if Self.isSeen {
                let text = try XCTUnwrap(textView())
                new.makeFirstResponder(text)
                before = top
                try await press(38, "j")
                try await press(126, "\u{F700}")
                try await press(49, " ")
                try await press(48, "\t")
                XCTAssertEqual(text.string, " \tj", name)
                XCTAssertTrue(new.firstResponder === text, name)
                XCTAssertEqual([top, CGFloat(page ?? -1)], [before, 7], name)
                text.string = ""
                state.composerText = ""
                new.makeFirstResponder(nil)
                var tabs = 0
                while view.focusedCard !== segment, tabs < 8 {
                    try await press(48, "\t")
                    tabs += 1
                }
            } else { new.selectKeyView(following: segment.host) }
            XCTAssertTrue(view.focusedCard === segment, name)
            try draw("focus-\(name)")

            before = top
            var pages: [Int?] = []
            for key in [125, 125, 125, 126] as [UInt16] {
                try await press(key, key == 125 ? "\u{F701}" : "\u{F700}")
                pages.append(page)
            }
            // The app gives what is left over to no window behind the others.
            if Self.isSeen { XCTAssertEqual(pages, [0, 1, 2, 1], name) } else { input.choose(row: 1, of: card) }
            XCTAssertEqual(top, before, accuracy: 0.5, name)
            try draw("focus-\(name)-day")
            if Self.isSeen {
                try await press(36, "\r")
                XCTAssertEqual(page, own, name)
                try await press(126, "\u{F700}")
                XCTAssertEqual(page, 6, name)
            }

            try await press(53, "\u{1b}")
            XCTAssertEqual(page, own, name)
            XCTAssertTrue(view.focusedCard === segment, name)
            try await press(53, "\u{1b}")
            XCTAssertNil(view.focusedCard, name)
            XCTAssertEqual(hidden, 0, name)
            try await press(53, "\u{1b}")
            XCTAssertEqual(hidden, 1, name)

            // The keys that turn pages are for the conversation all the same.
            new.selectKeyView(following: segment.host)
            before = top
            try await press(116, "\u{F72C}")
            XCTAssertLessThan(top, before - 60, name)
            view.scroll(to: .y(before))

            // The list of the switcher has the arrows and Return as soon as it is there.
            new.selectKeyView(following: segment.host)
            XCTAssertTrue(view.focusedCard === segment, name)
            state.switcherVisible = true
            try await until("the card has no keys") { self.view.focusedCard == nil }
        }
    }

    /// Where it is clear, a click is for the app below, also after the drop, which takes no click at all.
    func testClicksGoThroughWhereThePromptIsClear() throws {
        let panel = PromptPanel(title: "") { _ in false }
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        panel.setFrame(NSRect(x: screens.minX - 40_000, y: screens.minY - 40_000, width: 100, height: 100), display: false)
        panel.orderBack(nil)
        defer { panel.close() }
        for _ in 0..<2 {
            panel.takesInput = false
            XCTAssertTrue(panel.ignoresMouseEvents)
            XCTAssertFalse(panel.canBecomeKey)
            panel.takesInput = true
            XCTAssertFalse(panel.ignoresMouseEvents)
            XCTAssertEqual(ClickThrough.isOn(panel), true)
        }
    }

    /// The real one, which has the keyboard while another app is in front. It is seen for some seconds.
    func testAWeekAndTheKeysOfThePrompt() async throws {
        guard Self.isSeen else { throw XCTSkip("set HC_SEEN=1") }
        for isDark in [false, true] {
            await start(isDark: isDark, isPrompt: true)
            let prompt = PromptController(appState: state, menuBar: NoMenuBar()) { _ in }
            let others = NSApp.windows
            await prompt.prepare(OpenRequest())
            let panel = try XCTUnwrap(NSApp.windows.first { $0.title == SharedCopy.shared.ask.action && !others.contains($0) })
            panel.ignoresMouseEvents = true
            panel.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
            window = panel
            prompt.open()
            defer { panel.orderOut(nil) }
            let segment = try await week(after: [])
            try await until("it has the keyboard") { panel.isKeyWindow }
            let name = "prompt-\(isDark ? "dark" : "light")"
            let card = try XCTUnwrap(segment.host.model.card), input = segment.host.root.input
            var page: Int? { input.page(of: card) }
            let text = try XCTUnwrap(textView())
            panel.makeFirstResponder(text)
            try await press(38, "j")
            try await press(126, "\u{F700}")
            XCTAssertEqual(text.string, "j", name)
            XCTAssertEqual(page, 7, name)
            // Tab writes one there.
            try await press(48, "\t", .control)
            for _ in 0..<8 where view.focusedCard !== segment { try await press(48, "\t") }
            XCTAssertTrue(view.focusedCard === segment, name)
            try await press(125, "\u{F701}")
            try await press(125, "\u{F701}")
            XCTAssertEqual(page, 1, name)
            try draw("focus-\(name)")
            try await press(49, " ")
            XCTAssertEqual(page, 7, name)
            try await press(126, "\u{F700}")
            XCTAssertEqual(page, 6, name)
            try await press(53, "\u{1b}")
            XCTAssertEqual(page, 7, name)
            XCTAssertTrue(panel.isVisible, name)
            try await press(53, "\u{1b}")
            try await until("it is closed") { !panel.isVisible }
        }
    }

    /// The card of a week at the end of a conversation.
    private func week(after others: [String] = ["a long answer"]) async throws -> CardSegment {
        for (count, text) in (others + ["the week"]).enumerated() {
            await ask(text)
            try await until("\(text) is there") { self.turns.count == count + 1 && !self.state.isStreaming && self.view.blank == 0 }
        }
        try await until("its card is there") { self.cards().contains { $0.window != nil } }
        try await Task.sleep(for: .milliseconds(700))
        return try XCTUnwrap(cards().last)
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

    func testAnAnswerAndItsCardsAreOneSheet() async throws {
        for isDark in [false, true] {
            let name = isDark ? "dark" : "light"
            await launch(isDark: isDark)
            await ask("one after the other")
            try await until("both cards are there") { self.view.sheets.map(\.isPrompt) == [true, false] && self.cards().count == 2 && !self.state.isStreaming }
            try await until("their pages have painted") { self.view.blank == 0 }
            XCTAssertEqual(state.pageHeight, view.sheets.last.map { $0.top + $0.height })
            for (above, below) in zip(view.sheets, view.sheets.dropFirst()) {
                XCTAssertEqual(below.top - above.top - above.height, 14, accuracy: 0.01)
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
            let limit = view.scrollView.frame.height
            XCTAssertGreaterThan(view.contentHeight, limit + 200)
            view.scroll(to: .y(150))
            // The glass goes on over both edges: no corner of it is in sight.
            XCTAssertEqual(glass, [NSRect(x: 52, y: -60, width: 715, height: limit + 120)])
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
        XCTAssertEqual(PromptView.top(of: 780, in: 860), PromptView.roof)
        XCTAssertEqual(PromptView.top(of: 900, in: 860), PromptView.roof)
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
        XCTAssertTrue(scene.isOpen)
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
