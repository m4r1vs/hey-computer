import AppKit
import SwiftUI
import ViewerCards
@testable import ViewerConversation
@testable import ViewerMarkdown
@testable import ViewerShared
@preconcurrency import WebKit
import XCTest

let repository = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../../../").standardizedFileURL

/// The conversation as the app has it, in a window that nobody sees, 40,000 points
/// away from every screen.
@MainActor
final class ConversationStage {
    final class FarWindow: NSWindow {
        /// AppKit scrolls at the pace of the window's screen, and this one has none.
        override var screen: NSScreen? { NSScreen.screens.first }
        /// Or the pool would take the window for a hidden one.
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
        override var canBecomeKey: Bool { false }
        override var canBecomeMain: Bool { false }
        @objc func _hasActiveAppearance() -> Bool { true }
        @objc func _hasKeyAppearance() -> Bool { true }
        @objc func _hasMainAppearance() -> Bool { true }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    let window: FarWindow
    let model: ConversationModel
    var view: ConversationView { model.view }

    init(size: NSSize = NSSize(width: 900, height: 900), isDark: Bool = false) {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        window = FarWindow(
            contentRect: NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: size),
            styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.sharingType = .none
        window.collectionBehavior = [.transient, .ignoresCycle, .fullScreenNone]
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        let assets = repository.appendingPathComponent("assets")
        model = ConversationModel(
            assets: MarkdownAssets(file: { try? Data(contentsOf: assets.appendingPathComponent($0)) }, image: { _ in nil }),
            look: PageLook(
                isDark: isDark, primaryRgb: isDark ? "67, 133, 190" : "32, 94, 166", secondaryRgb: isDark ? "67, 133, 190" : "32, 94, 166",
                onPrimaryHex: isDark ? "#100F0F" : "#FFFCF0", remarkable: false, noOutput: "(no output)"
            ),
            cards: CardContext(
                copy: SharedCopy.fallback.card, code: (try? CodeColors(data: Data(contentsOf: assets.appendingPathComponent("code.json")))) ?? CodeColors(),
                accent: isDark ? Color(red: 0.263, green: 0.522, blue: 0.745) : Color(red: 0.125, green: 0.369, blue: 0.651)
            ),
            copy: .fallback
        )
        // WebKit runs no animation frames in a window that cannot be seen, and a page
        // that has not painted is not shown.
        model.view.pool.onCreate = { page in
            let selector = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
            guard page.responds(to: selector), let method = page.method(for: selector) else { return }
            unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector, Bool) -> Void).self)(page, selector, false)
        }
        let content = NSView(frame: NSRect(origin: .zero, size: size))
        window.contentView = content
        model.view.frame = content.bounds
        content.addSubview(model.view)
        window.orderBack(nil)
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
    }

    func close() {
        window.orderOut(nil)
        window.close()
    }

    func resize(width: CGFloat, height: CGFloat) {
        window.setContentSize(NSSize(width: width, height: height))
        window.contentView!.frame = NSRect(x: 0, y: 0, width: width, height: height)
        view.frame = window.contentView!.bounds
    }

    func load(_ turns: [AnyCodable], id: String = "a", place: ConversationView.Place? = nil) {
        model.receive("thread_loaded", ["thread": ["id": .string(id), "title": "A", "turns": .array(turns)]], stream: nil, place: place)
    }

    var clip: NSClipView { view.scrollView.contentView }
    var y: CGFloat { clip.bounds.minY }
    var endY: CGFloat { view.scrollView.documentView!.frame.height - clip.bounds.height }

    /// As the reader's own scrolling, which the view hears of from the clip view.
    func readerScrolls(to y: CGFloat) {
        clip.scroll(to: NSPoint(x: 0, y: max(0, min(y, endY))))
        view.scrollView.reflectScrolledClipView(clip)
    }

    func until(
        _ what: String, timeout: TimeInterval = 10, file: StaticString = #filePath, line: UInt = #line, _ isTrue: () -> Bool
    ) async {
        let end = Date(timeIntervalSinceNow: timeout)
        while Date.now < end {
            if isTrue() { return }
            try? await Task.sleep(for: .milliseconds(4))
        }
        XCTFail("not in \(timeout) s: \(what)", file: file, line: line)
    }

    /// Everything in sight is painted, and no height has changed for a while.
    func settle(file: StaticString = #filePath, line: UInt = #line) async {
        await until("everything in sight has painted", file: file, line: line) { self.view.blank == 0 }
        var last = view.corrections
        var since = Date.now
        await until("the heights are known", file: file, line: line) {
            if self.view.corrections != last { (last, since) = (self.view.corrections, .now) }
            return Date.now.timeIntervalSince(since) > 0.25
        }
    }

    /// What is in sight. The web pages are not in what AppKit draws, so each is put
    /// where it is.
    func picture(background: NSColor) async throws -> Data {
        let content = window.contentView!
        let bitmap = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(content.bounds.width * 2), pixelsHigh: Int(content.bounds.height * 2),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0
        ))
        bitmap.size = content.bounds.size
        content.cacheDisplay(in: content.bounds, to: bitmap)
        var pages: [(NSImage, NSRect)] = []
        for page in view.pool.pages where page.alphaValue == 1 && page.superview is MarkdownPartView {
            let frame = page.convert(page.bounds, to: content)
            guard frame.intersects(content.bounds) else { continue }
            pages.append((try await page.takeSnapshot(configuration: nil), frame))
        }
        let image = NSImage(size: content.bounds.size)
        image.addRepresentation(bitmap)
        let result = try XCTUnwrap(bitmap.copy() as? NSBitmapImageRep)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: result)
        background.setFill()
        content.bounds.fill()
        image.draw(in: content.bounds)
        for (page, frame) in pages { page.draw(in: frame) }
        NSGraphicsContext.restoreGraphicsState()
        return try XCTUnwrap(result.representation(using: .png, properties: [:]))
    }
}

/// Turns as the bridge sends them. All words are made up.
enum Made {
    static let sentences = [
        "The keeper of the northern lamp counted the swells before breakfast, as she had every morning since the autumn storms.",
        "Bread wants patience more than it wants flour, and the second rise is where most of the taste is made.",
        "Nobody had told the cartographer that the river moved, so the map and the valley slowly parted ways.",
        "Between the two orchards ran a wall that nobody owned and everybody repaired.",
        "Old rope remembers every knot, which is why the riggers never trusted a line they had not coiled themselves.",
    ]

    static func prose(_ count: Int, from: Int = 0) -> String {
        (0..<count).map { sentences[($0 + from) % sentences.count] }.joined(separator: " ")
    }

    static func markdown(_ id: String, _ html: String, first: Bool = true, after: String? = nil) -> AnyCodable {
        [
            "type": "markdown", "id": .string(id), "html": .string(html),
            "text": .string(html.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)),
            "first": .bool(first), "after": after.map(AnyCodable.string) ?? .null, "headings": [],
        ]
    }

    static func card(_ widget: AnyCodable) -> AnyCodable {
        let id = widget["id"]?.stringValue ?? ""
        return ["type": "card", "id": .string("c:\(id)"), "widgetId": .string(id)]
    }

    /// A card of `tests/fixtures/widgets`.
    static func widget(_ id: String, _ fixture: String) throws -> AnyCodable {
        let file = repository.appendingPathComponent("tests/fixtures/widgets/\(fixture).json")
        let raw = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
        return ["id": .string(id), "kind": "a", "title": "a", "rev": "r", "view": raw["view"] ?? .null]
    }

    static func turn(
        _ id: UInt64, prompt: String = "And what about the ferry?", status: String = "completed",
        segments: [AnyCodable], widgets: [AnyCodable] = []
    ) -> AnyCodable {
        [
            "id": .string("\(id)"), "turnId": .uint(id), "conversationId": 1, "prompt": .string(prompt), "status": .string(status),
            "createdAt": "09:41", "markdown": "words", "html": "<p>words</p>", "segments": .array(segments), "widgets": .array(widgets),
        ]
    }

    /// Answers of very different length.
    static func thread(_ count: Int) -> [AnyCodable] {
        (1...count).map { index in
            let paragraphs = (0..<(index * 7 % 11 + 1)).map { "<p>\(prose(index % 4 + 1, from: $0))</p>" }.joined()
            return turn(UInt64(index), segments: [markdown("m0", paragraphs)])
        }
    }
}
