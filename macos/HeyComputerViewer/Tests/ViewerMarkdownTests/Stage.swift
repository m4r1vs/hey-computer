import AppKit
@testable import ViewerMarkdown
@preconcurrency import WebKit
import XCTest

let repository = URL(fileURLWithPath: #filePath)
    .appendingPathComponent("../../../../../").standardizedFileURL

/// A window that nobody sees, 40,000 points away from every screen, with a
/// conversation in it that does what the app's scroller will do: remembered
/// heights, and changes of height that leave in place what is being read.
@MainActor
final class Stage {
    enum Item {
        /// Prompts and cards, which are not web views.
        case native(CGFloat)
        case part(MarkdownPart, height: CGFloat, state: PartState = PartState())
    }

    final class Document: NSView {
        override var isFlipped: Bool { true }
    }

    private final class FarWindow: NSWindow {
        /// AppKit scrolls at the pace of the window's screen, and this one has none.
        override var screen: NSScreen? { NSScreen.screens.first }
        override var canBecomeKey: Bool { false }
        override var canBecomeMain: Bool { false }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    static let width: CGFloat = 760
    static let look = PageLook(
        isDark: false, primaryRgb: "115, 132, 50", secondaryRgb: "74, 105, 158", onPrimaryHex: "#FFFCF0",
        remarkable: true, noOutput: "(no output)"
    )

    let window: NSWindow
    let scrollView: NSScrollView
    let document = Document()
    let pool: MarkdownPool
    private(set) var views: [MarkdownPartView] = []
    var actions: [PartAction] = []
    /// What each height report changed, in points.
    var corrections: [CGFloat] = []
    private var tops: [(view: NSView, gapBefore: CGFloat)] = []
    private var isLayingOut = false
    private var scrollObserver: (any NSObjectProtocol)?

    init(height: CGFloat = 900, image: @escaping @MainActor (URL) async -> (data: Data, mime: String)? = { _ in nil }) {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let size = NSSize(width: Self.width, height: height)
        window = FarWindow(
            contentRect: NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: size),
            styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.sharingType = .none
        window.collectionBehavior = [.transient, .ignoresCycle, .fullScreenNone]
        scrollView = NSScrollView(frame: NSRect(origin: .zero, size: size))
        scrollView.documentView = document
        window.contentView = NSView(frame: scrollView.frame)
        window.contentView!.addSubview(scrollView)
        let assets = repository.appendingPathComponent("assets")
        pool = MarkdownPool(
            assets: MarkdownAssets(file: { try? Data(contentsOf: assets.appendingPathComponent($0)) }, image: image),
            look: Self.look
        )
        // WebKit runs no animation frames in a window that cannot be seen, and a
        // page that has not painted is not shown. Only the tests turn that off.
        pool.onCreate = { SPI.set($0, "_setWindowOcclusionDetectionEnabled:", false) }
        scrollView.contentView.postsBoundsChangedNotifications = true
        scrollObserver = NotificationCenter.default.addObserver(
            forName: NSView.boundsDidChangeNotification, object: scrollView.contentView, queue: nil
        ) { [weak self] _ in MainActor.assumeIsolated { self?.place() } }
        window.orderBack(nil)
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
    }

    func close() {
        if let scrollObserver { NotificationCenter.default.removeObserver(scrollObserver) }
        window.orderOut(nil)
        window.close()
    }

    var visible: NSRect { scrollView.contentView.bounds }

    func show(_ items: [Item]) {
        for (view, _) in tops { view.removeFromSuperview() }
        tops = []
        views = []
        for item in items {
            switch item {
            case .native(let height):
                let view = NSView(frame: NSRect(x: 0, y: 0, width: Self.width, height: height))
                document.addSubview(view)
                tops.append((view, 20))
            case .part(let part, let height, let state):
                let view = MarkdownPartView(frame: NSRect(x: 0, y: 0, width: Self.width, height: height))
                view.show(part, state: state)
                view.onHeight = { [weak self, weak view] in
                    if let self, let view { self.resize(view, to: $0) }
                }
                view.onAction = { [weak self] in self?.actions.append($0) }
                document.addSubview(view)
                views.append(view)
                tops.append((view, part.after == nil ? 20 : 0))
            }
        }
        layout()
        place()
    }

    private func layout() {
        var y: CGFloat = 0
        for (view, gap) in tops {
            y += gap
            view.setFrameOrigin(NSPoint(x: 0, y: y))
            y += view.frame.height
        }
        document.setFrameSize(NSSize(width: Self.width, height: max(y, visible.height)))
        scrollView.reflectScrolledClipView(scrollView.contentView)
    }

    private func resize(_ view: MarkdownPartView, to height: CGFloat) {
        let delta = height - view.frame.height
        corrections.append(delta)
        let y = visible.minY + (view.frame.minY < visible.minY ? delta : 0)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        isLayingOut = true
        view.setFrameSize(NSSize(width: Self.width, height: height))
        layout()
        scroll(to: y)
        isLayingOut = false
        CATransaction.commit()
        place()
    }

    func scroll(to y: CGFloat) {
        let y = max(0, min(y, document.frame.height - visible.height))
        scrollView.contentView.scroll(to: NSPoint(x: 0, y: y))
        scrollView.reflectScrolledClipView(scrollView.contentView)
    }

    func place() {
        if !isLayingOut { pool.place(views, visible: visible) }
    }

    /// The parts in the visible area, and how many of them are not all painted.
    var coverage: (seen: Int, blank: Int) {
        var result = (seen: 0, blank: 0)
        for view in views {
            let seen = view.frame.intersection(visible)
            guard seen.height >= 1, !seen.isNull else { continue }
            result.seen += 1
            if !view.isPainted(in: view.convert(seen, from: document)) { result.blank += 1 }
        }
        return result
    }

    func settle(timeout: TimeInterval = 10, file: StaticString = #filePath, line: UInt = #line) async {
        await until("everything visible has painted", timeout: timeout, file: file, line: line) {
            self.coverage.blank == 0
        }
    }

    /// As a crash would. A new page has no process at first, and 0 would be the
    /// process group of the tests.
    func endProcess(of page: MarkdownPage, file: StaticString = #filePath, line: UInt = #line) async {
        await until("it has a process", file: file, line: line) { SPI.processID(of: page) > 1 }
        let process = SPI.processID(of: page)
        if process > 1 { kill(process, SIGKILL) }
    }

    func until(
        _ what: String, timeout: TimeInterval = 10, file: StaticString = #filePath, line: UInt = #line,
        _ isTrue: () async -> Bool
    ) async {
        let end = Date(timeIntervalSinceNow: timeout)
        while Date.now < end {
            if await isTrue() { return }
            try? await Task.sleep(for: .milliseconds(4))
        }
        XCTFail("not in \(timeout) s: \(what)", file: file, line: line)
    }
}

/// Private calls of WebKit and the system, for tests and measurements only.
enum SPI {
    static func set(_ object: AnyObject, _ name: String, _ value: Bool) {
        let selector = NSSelectorFromString(name)
        guard object.responds(to: selector), let method = object.method(for: selector) else { return }
        unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector, Bool) -> Void).self)(object, selector, value)
    }

    static func processID(of view: WKWebView) -> pid_t {
        let selector = NSSelectorFromString("_webProcessIdentifier")
        guard view.responds(to: selector), let method = view.method(for: selector) else { return -1 }
        return unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector) -> Int32).self)(view, selector)
    }
}

extension MarkdownPage {
    /// Asks the page something as an answer's own script would, or as ours does.
    func ask(_ script: String, in world: WKContentWorld = MarkdownPage.world) async -> Any? {
        do {
            return try await callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: world)
        } catch {
            return "threw"
        }
    }

    /// A real click into the middle of the first element that `selector` names.
    func click(_ selector: String) async {
        let script = """
            const e = document.querySelector(\(String(reflecting: selector)));
            if (!e) return null;
            const b = e.getBoundingClientRect(); return [b.x + b.width / 2, b.y + b.height / 2];
            """
        guard let at = await ask(script) as? [Double], let window else {
            return XCTFail("nothing to click: \(selector)")
        }
        let point = convert(NSPoint(x: at[0], y: isFlipped ? at[1] : bounds.height - at[1]), to: nil)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let event = NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                pressure: type == .leftMouseDown ? 1 : 0
            )!
            type == .leftMouseDown ? mouseDown(with: event) : mouseUp(with: event)
        }
    }
}

extension MarkdownPart {
    /// Without the text, which only a page that keeps dying needs.
    init(
        html: String,
        isFirst: Bool = true,
        after: BlockKind? = nil,
        headings: [OpenHeading] = [],
        detailsBefore: Int = 0
    ) {
        self.init(html: html, text: "", isFirst: isFirst, after: after, headings: headings, detailsBefore: detailsBefore)
    }
}

/// The answer that the tests of `hc-markdown` cut into parts.
enum Golden {
    private struct File: Decodable {
        struct Segment: Decodable {
            let html: String
            let text: String
            let first: Bool
            let after: MarkdownPart.BlockKind?
            let headings: [MarkdownPart.OpenHeading]
        }

        let html: String
        let segments: [Segment]
    }

    private static let file: File = {
        let url = repository.appendingPathComponent("crates/hc-markdown/tests/parts.json")
        return try! JSONDecoder().decode(File.self, from: Data(contentsOf: url))
    }()

    static let parts = MarkdownPart.numbered(file.segments.map {
        MarkdownPart(html: $0.html, text: $0.text, isFirst: $0.first, after: $0.after, headings: $0.headings)
    })

    /// The same answer uncut.
    static let whole = MarkdownPart(
        html: String(file.html.dropFirst("<div class=\"markdown-content\">".count).dropLast("</div>".count))
    )
}
