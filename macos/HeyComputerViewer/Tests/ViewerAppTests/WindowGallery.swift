import AppKit
@testable import HeyComputerViewer
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

/// Pictures of the window beside its conversations, and of the controls of cards, in several theme
/// colors, to judge them:
///
/// ```sh
/// HC_GALLERY=<folder> swift test --package-path macos/HeyComputerViewer --filter WindowGallery
/// ```
///
/// All in them is made up. Run it alone: it makes this process look like the app in front to itself,
/// as controls have no color otherwise. Nothing can be seen, as in the `Gallery` of the cards.
@MainActor
final class WindowGallery: XCTestCase {
    private final class FrontApp: NSApplication {
        override var isActive: Bool { true }
        override var keyWindow: NSWindow? { WindowGallery.window }
        override var mainWindow: NSWindow? { WindowGallery.window }
    }

    private final class FarWindow: NSWindow {
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
        override var canBecomeKey: Bool { true }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
        @objc func _hasActiveAppearance() -> Bool { true }
        @objc func _hasKeyAppearance() -> Bool { true }
        @objc func _hasMainAppearance() -> Bool { true }
    }

    private static weak var window: FarWindow?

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
                for tab in SidebarTab.allCases {
                    let state = Self.state(file, tab)
                    try await draw(tab.rawValue, MainSplitView(appState: state))
                }
                let accent = ThemeManager(paletteFile: file).accent
                let sheets = VStack(spacing: 24) {
                    HStack(alignment: .top, spacing: 24) {
                        ExportSheetView(
                            documentTitle: "The ferry", hasExportableContent: true, accentColor: accent, onSelectFormat: { _ in }, onClose: {}
                        )
                        SnippetConfirmSheet(
                            request: SnippetConfirmState(code: "true", lang: "sh", preview: "true"), accentColor: accent,
                            onConfirm: {}, onCancel: {}
                        )
                    }
                    ShortcutsSheetView(accentColor: accent) {}
                }
                let question = PendingQuestion(question: "Which one do you want to take?", options: ["The early one", "None"])
                let lights = try Self.card("expand/hue_rooms"), every = try Self.card("authored/every_element")
                let cards = HStack(alignment: .top, spacing: 24) {
                    VStack(spacing: 24) {
                        TurnSteps(notes: [], label: "Thinking…", isOpen: false, toggle: {}, copy: .fallback)
                        TurnQuestion(question: question, answer: { _ in nil }, copy: .fallback)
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

    private static func card(_ fixture: String) throws -> some View {
        let file = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../tests/fixtures/widgets/\(fixture).json")
        let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file.standardizedFileURL))
        return CardView(
            card: try XCTUnwrap(Card(view: raw["view"])), input: CardInput(), isSuperseded: false,
            abilities: CardAbilities(hasDaemonActions: true), copy: SharedCopy.fallback.card, perform: { _ in .accepted }
        ).environment(\.codeColors, AssetResolver.codeColors(bootAssetsDir: nil))
    }

    private static func state(_ palette: URL, _ tab: SidebarTab) -> AppState {
        let state = AppState(bridge: BridgeClient(binaryOverride: "/usr/bin/false"), themeManager: ThemeManager(paletteFile: palette))
        let coding = [("running", "claude"), ("needs_attention", "agy"), ("idle", "claude"), ("failed", "claude"), ("stopped", "agy")]
            .enumerated().map { index, kind in
                CodingSessionItem(
                    id: "c\(index)", cli: kind.1, projectSlug: "boat", cwd: "/tmp/boat", title: "Mend the \(["sail", "rudder", "deck", "mast", "keel"][index])",
                    model: "a-model", status: kind.0, lastSummary: "The seams are sewn.",
                    lastError: kind.0 == "failed" ? "The needle broke." : nil, parentTurnId: 4, targetHost: "quay"
                )
            }
        let projects = [("active", "Boat"), ("paused", "Garden"), ("planning", "Shed")].map { status, title in
            ViewerProjectSummary(
                summary: ProjectSummary(slug: title.lowercased(), title: title, status: status, pinned: title == "Boat", repos: ["m/\(title)"]),
                threadCount: 3, activeCodingCount: title == "Boat" ? 2 : 0
            )
        }
        let schedules = [
            ViewerScheduleSummary(id: 1, name: "brief", title: "Morning brief", managed: true, running: true, humanSchedule: "Every day at 7:00", profile: "deep"),
            ViewerScheduleSummary(id: 2, name: "tide", title: "Tide table", humanSchedule: "Hourly", nextRunLocal: "10:00"),
            ViewerScheduleSummary(id: 3, name: "leak", title: "Leak check", humanSchedule: "Hourly", profile: "fast", consecutiveFailures: 2, lastError: "No sensor answered."),
            ViewerScheduleSummary(id: 4, name: "paint", title: "Paint", enabled: false, humanSchedule: "Mondays"),
        ]
        let memory = MemorySnapshot(
            readOnly: [ReadOnlyMemoryFile(path: "/tmp/AGENTS.md", content: "a", chars: 300)], targetFile: "/tmp/memory.md",
            targetContent: "The boat is blue.", targetMaxChars: 1_000, maxChars: 1_250
        )
        state.status = BridgeStatus(daemonConnected: tab != .memory, remoteMode: true)
        state.historyFeed = ViewerHistoryFeed(
            activeThreads: [
                ViewerActiveThread(
                    id: "9", turnId: 9, conversationId: 9, status: "needs_attention", profile: "deep", title: "Book the ferry",
                    pendingQuestion: PendingQuestion(question: "Which one do you want to take?")
                ),
                ViewerActiveThread(id: "8", turnId: 8, conversationId: 8, profile: "fast", projectSlug: "boat", elapsedSecs: 12, title: "Read the tides", latestStatus: "Reading"),
            ],
            items: ["fast", "deep", "carbon", "automated", ""].enumerated().map { index, profile in
                HistoryEntry(
                    id: "\(index)", turnId: UInt64(index + 1), turnCount: 2, title: "Conversation \(index)", answerSnippet: "The quay is wet.",
                    profile: profile, createdDate: "2026-03-14", createdAt: "09:41", projectSlug: index % 2 == 0 ? "boat" : nil
                )
            }
        )
        state.codingSessions = coding
        state.projects = projects
        state.schedules = schedules
        state.memorySnapshot = memory
        state.memoryDraft = String(repeating: "The boat is blue. ", count: 42)
        state.memoryDirty = true
        state.sidebarSelectionIndex = 1
        if tab == .projects {
            state.selectedProject = ViewerProjectDetail(summary: projects[0].summary, memory: memory, codingSessions: coding)
        }
        if tab == .schedules {
            state.selectedSchedule = ViewerScheduleDetail(summary: schedules[2], prompt: "Look for water.")
        }
        state.composerText = "When does the ferry leave?"
        state.composerHint = "Say what should be different"
        state.selectedProjectSlug = "boat"
        state.sidebarVisible = true
        state.selectedTab = tab
        state.toasts = [.init(kind: .success, message: "Saved", path: "/tmp/a"), .init(kind: .warning, message: "Nearly full"), .init(kind: .error, message: "Not sent"), .init(message: "A note")]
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
    private static func compose(_ window: NSWindow) -> CGImage? {
        typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { return nil }
        return unsafeBitCast(symbol, to: Create.self)(.null, 1 << 3, UInt32(window.windowNumber), 1 | 1 << 3)?.takeRetainedValue()
    }
}
