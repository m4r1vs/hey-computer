import AppKit
import os
@testable import HeyComputerViewer
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
@testable import ViewerVoice
import XCTest

/// Pictures of the window in all its states, of the switcher, and of the controls of cards, in several
/// theme colors, to judge them:
///
/// ```sh
/// HC_GALLERY=<folder> swift test --package-path macos/HeyComputerViewer --filter WindowGallery
/// ```
///
/// All in them is made up. Run it alone: it makes this process look like the app in front to itself,
/// as controls have no color otherwise. Nothing can be seen, as in the `Gallery` of the cards.
@MainActor
final class WindowGallery: XCTestCase {
    final class FrontApp: NSApplication {
        override var isActive: Bool { true }
        override var keyWindow: NSWindow? { WindowGallery.window }
        override var mainWindow: NSWindow? { WindowGallery.window }
    }

    final class FarWindow: NSWindow {
        // Without these its pages have nothing in them.
        override var screen: NSScreen? { NSScreen.screens.first }
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
        override var canBecomeKey: Bool { true }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
        @objc func _hasActiveAppearance() -> Bool { true }
        @objc func _hasKeyAppearance() -> Bool { true }
        @objc func _hasMainAppearance() -> Bool { true }
    }

    static weak var window: FarWindow?

    private static let palettes = [
        ("olive", "129, 145, 63"), ("red", "120, 20, 25"), ("yellow", "240, 210, 40"), ("gray", "128, 128, 128"),
    ]

    func testDrawTheWindow() async throws {
        guard let path = ProcessInfo.processInfo.environment["HC_GALLERY"] else { throw XCTSkip("set HC_GALLERY to a folder") }
        let folder = URL(fileURLWithPath: path)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        NSApplication.shared.setActivationPolicy(.prohibited)
        object_setClass(NSApplication.shared, FrontApp.self)
        for (name, rgb) in Self.palettes {
            let file = FileManager.default.temporaryDirectory.appendingPathComponent("hc-palette-\(UUID().uuidString).json")
            try ThemeTests.palette(rgb).write(to: file)
            defer { try? FileManager.default.removeItem(at: file) }
            for isDark in [false, true] {
                func draw(_ what: String, _ view: some View, _ size: NSSize = NSSize(width: 1_120, height: 700)) async throws {
                    let png = try await picture(of: view, size, isDark: isDark)
                    try png.write(to: folder.appendingPathComponent("window-\(what)-\(isDark ? "dark" : "light")-\(name).png"))
                }
                for scene in Scene.allCases {
                    let state = try await Self.state(file, scene, in: folder)
                    let window = WindowView(appState: state)
                    try await draw(scene.rawValue, window)
                    if scene == .thread || scene == .list, name == "olive" { try await Self.speak(state) { try await draw("\(scene.rawValue)-\($0)", window, NSSize(width: 1_120, height: 1_250)) } }
                    // Down to the one that failed.
                    if scene == .list, name == "olive" {
                        try await draw("list-tall", window, NSSize(width: 1_120, height: 1_250))
                        for _ in 0..<2 { state.library.move(by: 1) }
                        try await draw("list-keys", window)
                    }
                    if scene == .thread, name == "olive" {
                        try await draw("thread-small", window, NSSize(width: 760, height: 520))
                        state.switcher.reset()
                        state.switcherVisible = true
                        try await draw("switcher-small", window, NSSize(width: 760, height: 520))
                    }
                    await state.bridge.stop()
                }
                let presentation = PromptPresentation()
                presentation.isOpen = true
                let prompt = try await Self.state(file, .question, in: folder, isPrompt: true)
                // The system tells it in the app.
                prompt.themeManager.syncSystemColorScheme(isDark ? .dark : .light)
                let ask = PromptView(appState: prompt, scene: PromptScene(isOpen: true)).background { OverlayTests.behind(isDark) }
                let room = NSSize(width: PromptView.width + 2 * PromptView.margin, height: 860)
                try await draw("ask", ask, room)
                if name == "olive" { try await Self.speak(prompt) { try await draw("ask-\($0)", ask, room) } }
                await prompt.bridge.stop()
                if name == "olive" {
                    for kind in [VoicePermissions.Kind.key, .microphone] {
                        let note = PermissionNote(kind: kind, copy: SharedCopy.shared.voice, accent: prompt.themeManager.accent) { _ in }
                        try await draw("permission-\(kind)", note.background { OverlayTests.behind(isDark) }, NSSize(width: 480, height: 260))
                    }
                }
                let state = try await Self.state(file, .list, in: folder)
                let picker = ConversationPicker(appState: state, limit: 9) { _ in }
                picker.selectFirst()
                try await draw("alone", SwitcherOverlay(
                    appState: state, picker: picker, presentation: presentation, showAll: {}, close: {}
                ).background { OverlayTests.behind(isDark) }, NSSize(width: 1_000, height: 800))
                await state.bridge.stop()
                let accent = ThemeManager(paletteFile: file).accent
                let sheets = VStack(spacing: 24) {
                    HStack(alignment: .top, spacing: 24) {
                        ExportSheetView(title: "The ferry", copy: .shared, onSelectFormat: { _ in }, onClose: {})
                        SnippetConfirmSheet(
                            request: SnippetConfirmState(code: "true", lang: "sh", preview: "true"), copy: .shared, accentColor: accent,
                            onConfirm: {}, onCancel: {}
                        )
                    }
                    ShortcutsSheetView(copy: .shared) {}
                }
                .themeColor(accent)
                let question = PendingQuestion(question: "Which one do you want to take?", options: ["The early one, at seven from the north quay", "The one at nine", "None"])
                let lights = try Self.card("expand/hue_rooms"), every = try Self.card("authored/every_element")
                let cards = HStack(alignment: .top, spacing: 24) {
                    VStack(spacing: 24) {
                        TurnSteps(notes: [], label: "Thinking…", isOpen: false, toggle: {}, copy: .shared)
                        TurnQuestion(question: question, answer: { _ in nil }, copy: .shared)
                        lights
                    }
                    every
                }
                try await draw(
                    "cards", cards.padding(24).frame(maxHeight: .infinity, alignment: .top).themeColor(accent),
                    NSSize(width: 1_120, height: 1_900)
                )
                try await draw("sheets", sheets.padding(24), NSSize(width: 1_120, height: 1_150))
            }
        }
    }

    /// The title lies where the title bar of the system is, which must not take its clicks.
    func testTheTitleTakesAClick() async throws {
        guard ProcessInfo.processInfo.environment["HC_GALLERY"] != nil else { throw XCTSkip("set HC_GALLERY to a folder") }
        NSApplication.shared.setActivationPolicy(.prohibited)
        object_setClass(NSApplication.shared, FrontApp.self)
        let state = try await Self.state(URL(fileURLWithPath: "/nowhere"), .thread, in: FileManager.default.temporaryDirectory)
        // As the app makes it, in a window that stays out of sight.
        let real = AppDelegate.makeWindow(state)
        let window = FarWindow(contentRect: real.frame, styleMask: real.styleMask, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        (window.titleVisibility, window.titlebarAppearsTransparent) = (real.titleVisibility, real.titlebarAppearsTransparent)
        window.toolbar = NSToolbar()
        (window.toolbarStyle, window.titlebarSeparatorStyle) = (real.toolbarStyle, real.titlebarSeparatorStyle)
        let content = real.contentViewController
        real.contentViewController = nil
        window.contentViewController = content
        Self.window = window
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let frame = NSRect(x: screens.minX - 40_000, y: screens.minY - 40_000, width: 1_000, height: 700)
        window.setFrame(frame, display: false)
        window.orderBack(nil)
        defer { window.close() }
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
        try await Task.sleep(for: .milliseconds(600))
        func click(_ x: CGFloat, fromTop y: CGFloat = 26) async throws {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                window.sendEvent(try XCTUnwrap(NSEvent.mouseEvent(
                    with: type, location: NSPoint(x: x, y: 700 - y), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
                )))
            }
            try await Task.sleep(for: .milliseconds(600))
        }
        try await click(560)
        XCTAssertFalse(state.switcherVisible, "there is nothing")
        try await click(140)
        XCTAssertTrue(state.switcherVisible)
        try await click(500, fromTop: 690)
        XCTAssertFalse(state.switcherVisible, "a click beside it closes it")
        await state.bridge.stop()
    }

    /// The button of an empty composer, and with words coming in, and an answer that is read aloud.
    private static func speak(_ state: AppState, draw: (String) async throws -> Void) async throws {
        let settings = try XCTUnwrap(UserDefaults(suiteName: "hc-gallery"))
        defer { settings.removePersistentDomain(forName: "hc-gallery") }
        let words = OSAllocatedUnfairLock(initialState: "Which one is less crowded?")
        let voice = VoiceController(
            window: state, prompt: AppState(isPrompt: true),
            surroundings: .init(places: { (nil, nil) }, show: { _ in }, settle: {}, hasKeyboard: { true }, explain: { _, _ in }),
            settings: settings, source: ReadySource(), makeEar: { ToldEar(words) }, voice: SilentVoice(),
            tap: HoldKeyTap(isAllowed: { false })
        )
        try await draw("voice")
        voice.toggleDictation(into: state)
        // Dictation stops what is read, so the two are together only here, to be seen in one picture.
        voice.reader.read(["It leaves at nine."], in: .en, of: SpokenAnswers.name(ofTurn: 3), isWhole: true)
        try await draw("dictating")
        _ = voice.escape()
        voice.start()
        state.conversation.view.scroll(to: .y(150))
        try await draw("no-key")
        voice.stop()
    }

    private static func card(_ fixture: String) throws -> some View {
        let file = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../tests/fixtures/widgets/\(fixture).json")
        let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file.standardizedFileURL))
        return CardView(
            card: try XCTUnwrap(Card(view: raw["view"])), input: CardInput(), isSuperseded: false,
            abilities: CardAbilities(hasDaemonActions: true), copy: SharedCopy.shared.card, perform: { _ in .accepted }
        ).environment(\.codeColors, AssetResolver.codeColors(bootAssetsDir: nil))
    }

    enum Scene: String, CaseIterable { case list, search, none, thread, working, queued, question, switcher, document, notices }

    /// What the bridge would say, of which the app asks for the list and the conversation.
    private static let bridge = #"""
    #!/usr/bin/perl
    use strict; use warnings; use JSON::PP;
    $| = 1;
    my $json = JSON::PP->new;
    local $/; open my $f, "<", "$0.json"; my $data = $json->decode(<$f>); close $f; $/ = "\n";
    while (<STDIN>) {
        my $line = $json->decode($_);
        print $json->encode({id => $line->{id}, ok => JSON::PP::true, data => $data->{$line->{cmd}{type}} // {}}), "\n";
    }
    """#

    static func state(_ palette: URL, _ scene: Scene, in folder: URL, isPrompt: Bool = false) async throws -> AppState {
        let question = PendingQuestion(question: "Do you want me to book the ferry at nine?", kind: "yes_no", askedAtMs: 1)
        func words(_ count: Int) -> String {
            (1...count).map { "<h2>Part \($0)</h2><p>The ferry to the island leaves from the <strong>north quay</strong> at \($0) o'clock. It takes the long way when the wind is from the west, and nobody minds.</p><ul><li>a rope</li><li>a lamp</li></ul>" }.joined()
        }
        var turns = [
            ViewerTurn(id: "3", turnId: 3, conversationId: 3, prompt: "When does the ferry to the island leave, and from where?", status: "completed", markdown: "a", html: words(3)),
            ViewerTurn(id: "4", turnId: 4, conversationId: 3, prompt: "And on Sunday?", status: "completed", markdown: "a", html: words(2)),
        ]
        switch scene {
        case .working, .queued: turns.append(ViewerTurn(id: "9", turnId: 9, conversationId: 3, prompt: "Then book it.", status: "running", markdown: "a", html: "<p>I look at the timetable of the harbour first.</p>"))
        case .question: turns.append(ViewerTurn(id: "9", turnId: 9, conversationId: 3, prompt: "Then book it.", status: "needs_attention", pendingQuestion: question))
        default: break
        }
        let day = { (ago: Int) in Calendar.current.date(byAdding: .day, value: -ago, to: .now)! }
        var items = [
            ("When does the ferry leave?", "At nine, from the north quay.", 0), ("Paint for the deck", "Two coats, and a day between them.", 0),
            ("A name for the boat", "Three that nobody else in the harbour has.", 0), ("The wind on Sunday", "", 1),
            ("Ropes that do not rot", "Polyester, and not nylon where it must not stretch.", 1), ("Mend the sail", "", 3),
            ("What a brass heron costs", "More than a wooden one.", 3), ("Tides of the week", "High water is at four.", 9),
            ("Who has the key of the shed", "Nobody has said.", 9), ("Lamps for the mast", "One white, one red and one green.", 9),
        ].enumerated().map { index, item in
            HistoryEntry(
                id: "\(index)", turnId: UInt64(index + 4), conversationId: UInt64(index + 3), title: item.0, answerSnippet: item.1,
                createdAtMs: Int64(day(item.2).timeIntervalSince1970 * 1_000) - 420_000, createdDate: day(item.2).localDate, status: "completed"
            )
        }
        items[1].unseen = true
        (items[3].status, items[5].status) = ("failed", "cancelled")
        let feed = scene == .none ? ViewerHistoryFeed() : ViewerHistoryFeed(
            activeThreads: [
                ViewerActiveThread(id: "29", turnId: 29, conversationId: 29, status: "needs_attention", elapsedSecs: 65, title: "Book the ferry", pendingQuestion: question),
                ViewerActiveThread(id: "28", turnId: 28, conversationId: 28, elapsedSecs: 12, title: "Read the tides", latestStatus: "Reading the table of the harbour"),
                ViewerActiveThread(id: "27", turnId: 27, conversationId: 27, status: "queued", title: "Sort the photos"),
            ],
            items: items
        )
        let thread = ViewerThread(id: "3", title: "When does the ferry leave?", turns: turns)
        func json(_ value: some Encodable) throws -> Any { try JSONSerialization.jsonObject(with: JSONEncoder().encode(value)) }
        let data: [String: Any] = try [
            "load_history": json(feed), "load_thread": json(thread), "boot": ["assetsDir": "", "profileThinkingLabels": [:], "remarkableAvailable": false, "remarkableDir": "", "hasSounds": false],
            "render_markdown_file": ["title": "Knots", "filePath": "/tmp/notes/knots.md", "html": words(6), "markdown": "a"],
        ]
        let script = FileManager.default.temporaryDirectory.appendingPathComponent("hc-gallery-\(UUID().uuidString)")
        try bridge.write(to: script, atomically: true, encoding: .utf8)
        try JSONSerialization.data(withJSONObject: data).write(to: URL(fileURLWithPath: script.path + ".json"))
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        let state = AppState(bridge: BridgeClient(binaryOverride: script.path), themeManager: ThemeManager(paletteFile: palette), isPrompt: isPrompt)
        state.conversation.view.pool.onCreate = OverlayTests.letItPaint
        await state.boot()
        switch scene {
        case .list, .none: break
        case .search:
            state.library.query = "ferry"
            try await Task.sleep(for: .milliseconds(400))
        case .document: await state.openMarkdownFile("/tmp/notes/knots.md")
        default: await state.selectTurn(3)
        }
        switch scene {
        case .working, .queued:
            state.handleBridgeEvent(BridgeEvent(event: "stream_snapshot", streamId: "1", data: [
                "turnId": 9, "conversationId": 3, "status": "running", "prompt": "Then book it.", "html": .string(turns[2].html), "markdown": "a",
            ]))
            guard scene == .queued else { break }
            state.conversation.receive(.queued(conversationId: 3, message: InboxMessage(text: "And take the bicycles along.", turnId: 31)), stream: nil)
            state.conversation.receive("stream_inbox_queued", ["conversationId": 3, "message": ["text": "And take the bicycles along.", "from": "user"]], stream: 1)
            state.composerText = "Window seats, if there are any"
            state.conversation.view.scroll(to: .end)
        case .question: state.conversation.view.scroll(to: .end)
        case .switcher:
            state.switcher.reset()
            state.switcherVisible = true
        case .thread: state.composerText = ""
        case .notices:
            state.composerText = "When does the ferry leave?"
            state.composerHint = "Say what should be different"
            state.findVisible = true
            state.toasts = [.init(kind: .success, message: "Saved", path: "/tmp/a"), .init(kind: .warning, message: "Nearly full"), .init(kind: .error, message: "Not sent"), .init(message: "A note")]
        default: break
        }
        return state
    }

    private func picture(of view: some View, _ size: NSSize, isDark: Bool) async throws -> Data {
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let frame = NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: size)
        let window = FarWindow(contentRect: frame, styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        Self.window = window
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        window.backgroundColor = NSColor(FlexokiPalette.paperBackground(isDark: isDark))
        let host = NSHostingView(rootView: view)
        host.sizingOptions = []
        window.contentView = host
        window.setFrame(frame, display: false)
        window.orderBack(nil)
        defer { window.close() }
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
        window.becomeKey()
        try await Task.sleep(for: .milliseconds(900))
        if let field = Self.field(in: host) {
            window.makeFirstResponder(field)
            try await Task.sleep(for: .milliseconds(400))
        } else if let editor = Self.editor(in: host) {
            window.makeFirstResponder(editor)
            editor.setSelectedRange(NSRange(location: 0, length: min(12, editor.string.utf16.count)))
            try await Task.sleep(for: .milliseconds(200))
        }
        let bitmap = NSBitmapImageRep(cgImage: try XCTUnwrap(Self.compose(window), "nothing from the window server"))
        return try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
    }

    private static func editor(in view: NSView) -> NSTextView? {
        view as? NSTextView ?? view.subviews.lazy.compactMap { editor(in: $0) }.first
    }

    /// Of the question, whose ring is to be seen.
    private static func field(in view: NSView) -> NSTextField? {
        if let field = view as? NSTextField, field.isEditable, field.isBezeled { return field }
        return view.subviews.lazy.compactMap { field(in: $0) }.first
    }

    /// See the `Gallery` of the cards.
    static func compose(_ window: NSWindow) -> CGImage? {
        typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { return nil }
        return unsafeBitCast(symbol, to: Create.self)(.null, 1 << 3, UInt32(window.windowNumber), 1 | 1 << 3)?.takeRetainedValue()
    }
}
