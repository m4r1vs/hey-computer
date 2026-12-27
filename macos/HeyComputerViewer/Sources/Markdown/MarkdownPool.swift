import AppKit
@preconcurrency import WebKit

/// The web views of a conversation, and which part each one shows.
///
/// A page costs some 25 MB and another 28 MB for every 1,000 points that it
/// shows, whether they are visible or not. So there are only as many as are
/// needed near the visible area, and they go when they have not been needed for
/// a while.
@MainActor
public final class MarkdownPool {
    /// Pages that stay when the conversation is not to be seen.
    static let kept = 2
    /// How long a page may wait to be needed again.
    static let patience: Duration = .seconds(30)

    public var look: PageLook {
        didSet {
            guard look != oldValue else { return }
            for entry in entries { entry.page.apply(look) }
        }
    }

    /// Whether the conversation is to be seen. The owner says when it shows
    /// something else; `follow` says when the window is hidden.
    public var isInUse = true {
        didSet { if isInUse != oldValue { useChanged() } }
    }

    /// How much a page shows before another takes its place. In quick succession
    /// its process grew from 110 MB to 200 within 150,000 points and stayed below
    /// 240 up to 900,000; seconds later it was back at 100. So nothing is kept for
    /// good as far as that was measured, and beyond it no page goes.
    var wornOutAfter: CGFloat = 900_000

    private final class Entry {
        let page: MarkdownPage
        weak var view: MarkdownPartView?
        var stretch = 0
        var lastWanted: ContinuousClock.Instant

        init(page: MarkdownPage, now: ContinuousClock.Instant) {
            self.page = page
            lastWanted = now
        }
    }

    private struct Slot {
        let view: MarkdownPartView
        let stretch: Int
        let range: Range<CGFloat>
    }

    private var entries: [Entry] = []
    private var slots: [Slot] = []
    private var visible = NSRect.zero
    private var goingDown = true
    private var generation = 0
    private var isWindowVisible = true
    private var unusedSince: ContinuousClock.Instant?
    private var windowObserver: (any NSObjectProtocol)?
    private var trimming: Task<Void, Never>?

    /// Where pages wait: in the window, so that WebKit keeps them awake, but far
    /// from anything visible.
    private let parking = NSView(frame: NSRect(x: 0, y: -60_000, width: 760, height: 400))

    private let handler: PageSchemeHandler
    private let store = WKWebsiteDataStore.nonPersistent()
    private let script: String

    /// Every page that is created, for tests.
    var onCreate: ((MarkdownPage) -> Void)?
    private(set) var created = 0

    public init(assets: MarkdownAssets, look: PageLook) {
        self.look = look
        handler = PageSchemeHandler(assets: assets)
        script = assets.file("markdown.js").map { String(decoding: $0, as: UTF8.self) } ?? ""
    }

    isolated deinit {
        trimming?.cancel()
        if let windowObserver { NotificationCenter.default.removeObserver(windowObserver) }
    }

    var pages: [MarkdownPage] { entries.map(\.page) }

    public func deselect() async {
        for page in pages { await page.deselect() }
    }

    private var focused: MarkdownPage? {
        pages.first { page in (page.window?.firstResponder as? NSView)?.isDescendant(of: page) ?? false }
    }

    /// Whether the keys go to one of the pages.
    public var hasFocus: Bool { focused != nil }

    /// Whether they go to a button or a fold in it.
    public func hasFocusedControl() async -> Bool { await focused?.hasFocusedControl() ?? false }

    /// What is selected in a page on screen, or `nil`. Each page keeps its selection, so the one that the
    /// reader is in goes first.
    public func selectedText() async -> String? {
        let shown = pages.filter { $0.superview != nil }
        let focused = shown.filter { $0 === self.focused }
        for page in focused + shown.filter({ !focused.contains($0) }) {
            let text = try? await page.evaluateJavaScript("String(getSelection())", in: nil, contentWorld: MarkdownPage.world)
            if let text = text as? String, !text.isEmpty { return text }
        }
        return nil
    }

    // MARK: Placing

    /// Gives pages to the parts that need one. Call it after every scroll and
    /// whenever a frame or the list of parts has changed.
    ///
    /// `views` are the parts from top to bottom, at least those within a window's
    /// height of the visible area, all in one superview; `visible` is in its
    /// coordinates.
    public func place(_ views: [MarkdownPartView], visible: NSRect) {
        if abs(visible.minY - self.visible.minY) > 0.5 { goingDown = visible.minY > self.visible.minY }
        self.visible = visible
        slots = views.flatMap { view -> [Slot] in
            guard view.part != nil else { return [] }
            return MarkdownPartView.stretches(height: view.bounds.height).enumerated().map { index, range in
                let top = view.frame.minY
                return Slot(view: view, stretch: index, range: (top + range.lowerBound)..<(top + range.upperBound))
            }
        }
        if let host = views.first?.superview, parking.superview !== host { host.addSubview(parking) }
        assign()
    }

    private func assign(now: ContinuousClock.Instant = .now) {
        let slots = slots.filter { $0.view.wantsPages }
        guard isInUse, isWindowVisible, !slots.isEmpty else { return }
        let wanted = PagePlan.wanted(
            slots.map(\.range), visible: visible.minY..<visible.maxY, goingDown: goingDown,
            limit: PagePlan.limit(viewport: visible.height)
        ).map { slots[$0] }
        var missing: [Slot] = []
        for slot in wanted {
            if let entry = entries.first(where: { $0.view === slot.view && $0.stretch == slot.stretch }) {
                entry.lastWanted = now
            } else {
                missing.append(slot)
            }
        }
        for slot in missing {
            let entry = freeEntry(now: now) ?? makeEntry(now: now)
            entry.view = slot.view
            entry.stretch = slot.stretch
            entry.lastWanted = now
            generation += 1
            slot.view.mount(entry.page, stretch: slot.stretch, generation: generation)
        }
        scheduleTrim()
    }

    /// A page that nobody needs, unless it is worn out. As those that are needed
    /// have all been marked, there are never more than are needed at once.
    private func freeEntry(now: ContinuousClock.Instant) -> Entry? {
        let unneeded = entries.filter { $0.lastWanted < now }
        func distance(_ entry: Entry) -> CGFloat {
            guard let view = entry.view else { return .infinity }
            let middle = view.frame.minY + (CGFloat(entry.stretch) + 0.5) * MarkdownPartView.stretch
            return abs(min(middle, view.frame.maxY) - visible.midY)
        }
        // The one in which something is selected goes last.
        func isHeld(_ entry: Entry) -> Bool {
            (entry.page.window?.firstResponder as? NSView)?.isDescendant(of: entry.page) == true
        }
        let best = unneeded.max { a, b in
            isHeld(a) != isHeld(b) ? isHeld(a) : distance(a) < distance(b)
        }
        guard let best else { return nil }
        free(best)
        if best.page.pointsShown < wornOutAfter { return best }
        remove(best)
        return nil
    }

    private func makeEntry(now: ContinuousClock.Instant) -> Entry {
        let page = MarkdownPage(handler: handler, store: store, script: script, look: look)
        let entry = Entry(page: page, now: now)
        page.onDeath = { [weak self, weak entry] in
            guard let self, let entry else { return }
            self.died(entry)
        }
        entries.append(entry)
        created += 1
        onCreate?(page)
        return entry
    }

    private func died(_ entry: Entry) {
        let view = entry.view
        free(entry)
        remove(entry)
        if let view {
            view.onRetry = { [weak self] in self?.assign() }
            view.pageDied(stretch: entry.stretch, at: .now)
            if !view.wantsPages { for other in entries where other.view === view { free(other) } }
        }
        assign()
    }

    private func free(_ entry: Entry) {
        guard let view = entry.view else { return }
        entry.view = nil
        if view.page(at: entry.stretch) === entry.page { _ = view.unmount(entry.stretch) }
        parking.addSubview(entry.page)
    }

    private func remove(_ entry: Entry) {
        entry.page.onDeath = nil
        entry.page.removeFromSuperview()
        entries.removeAll { $0 === entry }
    }

    // MARK: Shrinking

    /// Counts the pool as unused while `window` cannot be seen.
    public func follow(_ window: NSWindow) {
        if let windowObserver { NotificationCenter.default.removeObserver(windowObserver) }
        windowObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didChangeOcclusionStateNotification, object: window, queue: .main
        ) { [weak self, weak window] _ in
            MainActor.assumeIsolated { self?.windowChanged(isVisible: window?.occlusionState.contains(.visible) ?? false) }
        }
        windowChanged(isVisible: window.occlusionState.contains(.visible))
    }

    private func windowChanged(isVisible: Bool) {
        guard isVisible != isWindowVisible else { return }
        isWindowVisible = isVisible
        useChanged()
    }

    private func useChanged() {
        if isInUse, isWindowVisible {
            unusedSince = nil
            assign()
        } else if unusedSince == nil {
            unusedSince = .now
            scheduleTrim()
        }
    }

    private func scheduleTrim() {
        guard trimming == nil, entries.count > Self.kept else { return }
        trimming = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.patience / 3)
                guard let self else { return }
                self.trim(now: .now)
                if self.entries.count <= Self.kept { break }
            }
            self?.trimming = nil
        }
    }

    /// Lets go of what has not been needed for `patience`.
    func trim(now: ContinuousClock.Instant) {
        // Someone who reads does not scroll: what is wanted is so without a call.
        assign(now: now)
        let isUnused = unusedSince.map { $0.duration(to: now) >= Self.patience } ?? false
        let stale = entries
            .filter { isUnused || (unusedSince == nil && $0.lastWanted.duration(to: now) >= Self.patience) }
            .sorted { $0.lastWanted < $1.lastWanted }
        for entry in stale.prefix(max(0, entries.count - Self.kept)) {
            free(entry)
            remove(entry)
        }
    }
}
