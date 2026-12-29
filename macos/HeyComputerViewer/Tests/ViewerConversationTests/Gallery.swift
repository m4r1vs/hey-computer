import AppKit
import SwiftUI
@testable import ViewerCards
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

/// Pictures of the cards of `tests/fixtures/widgets` and of the parts around an
/// answer, to judge their look:
///
/// ```sh
/// HC_GALLERY=<folder> swift test --package-path macos/HeyComputerViewer --filter Gallery
/// ```
///
/// `HC_GALLERY_ONLY=<name>,<name>` draws only those. No image is loaded and nothing
/// is done. The window server puts the pictures together, as only it draws glass,
/// from a window outside of all screens. The accent of a switch that is on is missing:
/// AppKit draws that only in the app in front.
/// `HC_GALLERY_PHOTO=<file>` stands in for the pictures of the cards. If that is a folder, each has
/// its own there, by the last part of its address.
@MainActor
final class Gallery: XCTestCase {
    /// Nobody sees it, but its controls are drawn as in the window in front.
    private final class FarWindow: NSWindow {
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
        override var canBecomeKey: Bool { false }
        // What controls of AppKit ask when they draw themselves, as this app is
        // never the active one. Only for the pictures.
        @objc func _hasActiveAppearance() -> Bool { true }
        @objc func _hasKeyAppearance() -> Bool { true }
        @objc func _hasMainAppearance() -> Bool { true }
        override var canBecomeMain: Bool { false }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    private struct Shot {
        let name: String
        let fixture: String
        var isSuperseded = false
        var isAnswering = false
    }

    private static let shots = [
        Shot(name: "album", fixture: "expand/album_of_the_day"),
        Shot(name: "album-without-cover", fixture: "expand/album_without_spotify"),
        Shot(name: "lights", fixture: "expand/hue_rooms"),
        Shot(name: "day-plan", fixture: "expand/day_plan"),
        Shot(name: "day-plan-done", fixture: "expand/day_plan_activated"),
        Shot(name: "calendar", fixture: "expand/calendar_agenda"),
        Shot(name: "day-plan-answering", fixture: "expand/day_plan", isAnswering: true),
        Shot(name: "day-plan-superseded", fixture: "expand/day_plan", isSuperseded: true),
        Shot(name: "transit", fixture: "expand/transit_board"),
        Shot(name: "tasks", fixture: "expand/tasks_journal"),
        Shot(name: "triage", fixture: "expand/dev_triage"),
        Shot(name: "memory", fixture: "expand/distill_diff"),
    ]

    /// Those that Computer wrote, by the names of their files.
    private static func authored(in repository: URL) throws -> [Shot] {
        try FileManager.default.contentsOfDirectory(atPath: repository.appendingPathComponent("tests/fixtures/widgets/authored").path)
            .filter { $0.hasSuffix(".json") }.sorted()
            .map { Shot(name: String($0.dropLast(5)), fixture: "authored/\($0.dropLast(5))") }
    }

    private static let accents: [(name: String, light: Color, dark: Color)] = [
        // Those of `FlexokiSurfacePalette`, without a wallpaper.
        ("blue", Color(red: 0.125, green: 0.369, blue: 0.651), Color(red: 0.263, green: 0.522, blue: 0.745)),
        // A theme color as a wallpaper gives it.
        ("green", Color(red: 0.506, green: 0.569, blue: 0.247), Color(red: 0.506, green: 0.569, blue: 0.247)),
        ("pink", Color(red: 0.761, green: 0.094, blue: 0.357), Color(red: 0.941, green: 0.384, blue: 0.573)),
    ]

    func testDrawTheCards() async throws {
        let repository = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../").standardizedFileURL
        for shot in try Self.shots + Self.authored(in: repository) {
            let file = repository.appendingPathComponent("tests/fixtures/widgets/\(shot.fixture).json")
            let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
            let card = try XCTUnwrap(Card(view: raw["view"]))
            try await draw(shot.name) {
                CardView(
                    card: card, input: CardInput(), isSuperseded: shot.isSuperseded,
                    abilities: CardAbilities(isAnswering: shot.isAnswering, hasDaemonActions: true),
                    copy: SharedCopy.fallback.card, image: { _ in Self.picture }, perform: { _ in .accepted }
                )
            }
        }
    }

    /// The cards that begin with a cover, at three widths.
    func testDrawTheTemplates() async throws {
        let repository = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../").standardizedFileURL
        let folder = repository.appendingPathComponent("tests/fixtures/widgets/expand")
        func draw(_ name: String, _ fixture: String, isSuperseded: Bool = false, _ use: (Card, CardInput) -> Void = { _, _ in }) async throws {
            let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: folder.appendingPathComponent("\(fixture).json")))
            try await drawTemplate(name, raw["view"], isSuperseded: isSuperseded, use)
        }
        func courses(_ card: Card) -> [CardNode.Course] {
            var courses: [CardNode.Course] = []
            card.walk { if case .course(let course) = $0 { courses.append(course) } }
            return courses
        }
        for file in try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted()
        where ["weather_", "recipe_", "calendar_", "merge_request_"].contains(where: file.hasPrefix) {
            let name = String(file.dropLast(5))
            try await draw(name, name)
            guard file.hasPrefix("calendar_") || file.hasPrefix("merge_request_") else { continue }
            // Of a week, also a day that is not the one it begins with.
            try await draw("\(name)-superseded-day", name, isSuperseded: true) { card, input in
                if let pages = card.pages { input.choose(row: pages.current == 3 ? 2 : 3, of: card) }
            }
        }
        for day in [2, 5] {
            try await draw("weather_rain_week-day-\(day)", "weather_rain_week") { $1.choose(day, in: courses($0)[0], of: $0) }
        }
        try await draw("weather_days_and_hours-hour", "weather_days_and_hours") {
            $1.setOpen("Hour by hour", true)
            $1.choose(2, in: courses($0)[1], of: $0)
        }
        try await draw("weather_rain_week-superseded", "weather_rain_week", isSuperseded: true)
        try await draw("recipe_negroni_photo-superseded", "recipe_negroni_photo", isSuperseded: true)
        try await draw("recipe_pancakes-changed", "recipe_pancakes") { card, input in
            card.walk { node in
                if case .stepper = node { input.set(.level(11), of: node, in: card) }
                if ["ingredient.1", "ingredient.5"].contains(node.name) { input.set(.tick(true), of: node, in: card) }
            }
        }
    }

    /// The cards in the folder `HC_LOOKS`: drafts, or those with real data, which stay outside of the
    /// repository. `HC_LOOKS_ACCENTS=3` draws each in three theme colors. Beside a card can stand what was pressed: `chosen` is a row of its
    /// head, `point` one of its course.
    func testDrawTheLooks() async throws {
        guard let place = ProcessInfo.processInfo.environment["HC_LOOKS"] else { throw XCTSkip("no HC_LOOKS") }
        let folder = URL(fileURLWithPath: place)
        for file in try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted() where file.hasSuffix(".json") {
            let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: folder.appendingPathComponent(file)))
            // Beside the cards can be what they were made of.
            if raw["view"]?.objectValue == nil { continue }
            try await drawTemplate(String(file.dropLast(5)), raw["view"], isSuperseded: raw["superseded"]?.boolValue == true) { card, input in
                if let row = raw["chosen"]?.intValue { input.choose(row: row, of: card) }
                if let point = raw["point"]?.intValue {
                    card.walk { if case .course(let course) = $0 { input.choose(point, in: course, of: card) } }
                }
            }
        }
    }

    private func drawTemplate(
        _ name: String, _ view: AnyCodable?, isSuperseded: Bool = false, _ use: (Card, CardInput) -> Void
    ) async throws {
        let repository = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../").standardizedFileURL
        let scenes = CardImageLoader(scene: { repository.appendingPathComponent("assets/scenes/\($0.rawValue).webp") })
        var made = try XCTUnwrap(Card(view: view))
        made.stored = "stored:/photo.jpg"
        let card = made, input = CardInput()
        use(card, input)
        try await draw(name, widths: [720, 560, 360], accents: ProcessInfo.processInfo.environment["HC_LOOKS_ACCENTS"].flatMap(Int.init) ?? 1) {
            CardView(
                card: card, input: input, isSuperseded: isSuperseded, abilities: CardAbilities(hasDaemonActions: true),
                copy: SharedCopy.fallback.card, image: { url in
                    if url.scheme == "scene" { return await scenes.image(at: url) }
                    return Self.photo(url)
                }, perform: { _ in .accepted }
            )
        }
    }

    private static func photo(_ url: URL) -> NSImage? {
        guard let place = ProcessInfo.processInfo.environment["HC_GALLERY_PHOTO"] else { return picture }
        let own = URL(fileURLWithPath: place).appendingPathComponent(url.lastPathComponent)
        guard let photo = (try? Data(contentsOf: own)).flatMap({ CardImageLoader.decode($0, as: .head) }) else { return picture }
        return NSImage(cgImage: photo, size: .zero)
    }

    func testDrawTheTurns() async throws {
        let copy = SharedCopy.fallback
        let notes = [
            StatusNote(atMs: 1_773_500_000_000, kind: "status", text: "Reading the calendar"),
            StatusNote(atMs: 1_773_500_004_000, kind: "question", text: "Which train do you want to take?", answer: "The early one"),
            StatusNote(atMs: 1_773_500_031_000, kind: "status", text: "Looking up the connection from Copenhagen to Lund on Saturday morning"),
        ]
        func turn(_ status: String = "completed", error: String? = nil, denied: [String] = []) -> ViewerTurn {
            ViewerTurn(
                id: "1", turnId: 1, prompt: "When do I have to leave for Lund, and what should I pack?\nI only take the small bag.",
                profile: "deep", status: status, errorMessage: error, scheduleName: "morning-digest", projectSlug: "lund",
                createdAt: "2026-03-14 07:00", durationMs: 8_400, wordCount: 412, denied: denied,
                toolIcons: ["calendar", "web"], markdown: "a"
            )
        }
        // The answer is a web view, which leaves nothing in such a picture.
        let answer = Text("The early train leaves at 09:12. Pack the passport, the charger and the slides, and leave at 08:20 by bike.")
            .frame(maxWidth: 720, alignment: .leading).frame(maxWidth: .infinity)
        try await draw("turn-done") {
            VStack(spacing: 16) {
                TurnPrompt(turn: turn(), copy: copy)
                TurnSteps(notes: notes, label: nil, isOpen: true, toggle: {}, copy: copy)
                answer
                TurnFooter(turn: turn(), showsInfo: true, copyAnswer: {}, openProject: { _ in }, openSchedule: { _ in }, copy: copy)
                TurnSteps(notes: notes, label: nil, isOpen: false, toggle: {}, copy: copy)
                TurnFooter(turn: turn(), showsInfo: false, copyAnswer: {}, openProject: nil, openSchedule: nil, copy: copy)
            }
        }
        try await draw("turn-live") {
            VStack(spacing: 16) {
                TurnPrompt(turn: turn(), copy: copy)
                TurnSteps(notes: notes, label: copy.turn.waitingForInput, isOpen: false, toggle: {}, copy: copy)
                TurnQuestion(
                    question: PendingQuestion(
                        question: "Which train do you want to take?",
                        options: ["The early one", "The one at 10:12, with a change in Malmö and a seat by the window", "None"]
                    ),
                    answer: { _ in nil }, copy: copy
                )
                TurnQuestion(question: PendingQuestion(question: "Shall I book it?", kind: "yes_no"), answer: { _ in nil }, copy: copy)
                TurnQueue(messages: [InboxMessage(text: "And the way back?"), InboxMessage(text: "By bus, if that is faster.")], copy: copy)
                TurnSteps(notes: [], label: copy.turn.thinking, isOpen: false, toggle: {}, copy: copy)
            }
        }
        try await draw("turn-ended") {
            VStack(spacing: 16) {
                TurnBanners(turn: turn("failed", error: "Network error: The server did not answer within 30 seconds."), copy: copy)
                TurnBanners(turn: turn(denied: ["rm -r build", "git push"]), copy: copy)
                TurnBanners(turn: turn("cancelled"), copy: copy)
                TurnNotice(notice: ConversationNotice(key: 1, cancelled: false, message: "The queue is full."), copy: copy)
                ConversationEmpty(title: "", subtitle: "", copy: copy).padding(.top, 40)
            }
        }
    }

    private func draw(
        _ name: String, widths: [CGFloat] = [720, 340], accents: Int = 3, @ViewBuilder _ content: @escaping () -> some View
    ) async throws {
        let environment = ProcessInfo.processInfo.environment
        guard let folder = environment["HC_GALLERY"] else { throw XCTSkip("set HC_GALLERY to a folder") }
        if let only = environment["HC_GALLERY_ONLY"], !only.split(separator: ",").contains(where: { $0 == name }) { return }
        try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        NSApplication.shared.setActivationPolicy(.prohibited)
        let colors = try CodeColors(data: Data(contentsOf: URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../assets/code.json").standardizedFileURL))
        for accent in Self.accents.prefix(accents) {
            for isDark in [false, true] {
                let page = HStack(alignment: .top, spacing: 24) {
                    ForEach(widths, id: \.self) { content().frame(width: $0) }
                }
                .padding(24)
                .background(isDark ? Color(red: 15 / 255, green: 10 / 255, blue: 9 / 255) : Color(red: 1, green: 252 / 255, blue: 240 / 255))
                .cardAccent(isDark ? accent.dark : accent.light)
                .environment(\.controlActiveState, .key)
                .environment(\.codeColors, colors)
                let png = try await picture(of: page, isDark: isDark)
                try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent(
                    "\(name)-\(isDark ? "dark" : "light")-\(accent.name).png"
                ))
            }
        }
    }

    /// No fixture has a picture, and none is loaded.
    private static let picture = ProcessInfo.processInfo.environment["HC_GALLERY_PHOTO"].flatMap(NSImage.init(contentsOfFile:))
        ?? NSImage(size: NSSize(width: 400, height: 400), flipped: false) { rect in
        NSGradient(colors: [.systemIndigo, .systemOrange])?.draw(in: rect, angle: 60)
        NSColor.white.withAlphaComponent(0.8).setFill()
        NSBezierPath(ovalIn: NSRect(x: 230, y: 220, width: 90, height: 90)).fill()
        return true
    }

    private func picture(of page: some View, isDark: Bool) async throws -> Data {
        let host = NSHostingView(rootView: page)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let window = FarWindow(
            contentRect: NSRect(x: screens.minX - 40_000, y: screens.minY - 40_000, width: 1_132, height: 100),
            styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        window.contentView = host
        // Only in a window are controls as high as they are shown.
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize
        window.setContentSize(size)
        window.orderBack(nil)
        // It gives the focus to the first view that can have it.
        window.makeFirstResponder(nil)
        defer { window.close() }
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(600))
        let bitmap = NSBitmapImageRep(cgImage: try XCTUnwrap(Self.compose(window), "nothing from the window server"))
        return try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
    }

    /// `CGWindowListCreateImage`, which the headers no longer offer. For a window
    /// of this process. Only tried where the terminal may record the screen.
    private static func compose(_ window: NSWindow) -> CGImage? {
        typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { return nil }
        let onlyThisWindow: UInt32 = 1 << 3, withoutShadow: UInt32 = 1, atFullSize: UInt32 = 1 << 3
        return unsafeBitCast(symbol, to: Create.self)(
            .null, onlyThisWindow, UInt32(window.windowNumber), withoutShadow | atFullSize
        )?.takeRetainedValue()
    }
}
