import AppKit
import SwiftUI
import ViewerCards
import ViewerMarkdown
import ViewerShared

/// Shows a conversation in a native scroll view: the blocks of a
/// `ConversationPage`, one below the other.
///
/// **Heights.** What is far away has a remembered or guessed height only. Cards and
/// the small parts are measured when they come near, before they are seen. A web
/// page tells its height some moments after it was given its part, and again when it
/// changes.
///
/// **What stays in place.** Every change goes through `change`, which moves the
/// scroll position in the same transaction as the frames. The reader's place is the
/// first block that begins in the visible area, or, if one covers it from its top on:
/// - the beginning of that block, if it grows because of what was written or of what
///   the reader did to it;
/// - its end otherwise, because then only what was known of its height was wrong, or
///   an image has come above.
///
/// Where the app has gone itself, to a turn or to words that were found, is held until
/// the reader scrolls (`goal`), because most heights become known only then.
///
/// **Sheets.** With a `sheet`, the view is no page: see `SheetStack`. The glass moves and grows
/// in the same transaction as the text on it.
///
/// **The end** is followed while something is being written and the reader is there.
/// Only the reader's own scrolling upwards ends that. Content that grows while a
/// gesture runs down does not, although the end is out of sight for a moment.
@MainActor
public final class ConversationView: NSView {
    /// What the small parts and the pages ask for.
    public struct Actions {
        public var toggleSteps: (_ turn: Int) -> Void = { _ in }
        public var answer: (_ turn: Int, _ text: String) async -> String? = { _, _ in nil }
        public var copyAnswer: (_ turn: Int) -> Void = { _ in }
        public var readAloud: (_ turn: Int) -> Void = { _ in }
        public var queue: (QueueAction, InboxMessage) -> Void = { _, _ in }
        public var part: (_ turn: Int, PartAction) -> Void = { _, _ in }

        public init() {}
    }

    /// What is read aloud now. Without it no answer has a button for that.
    public var aloud: Aloud?

    /// Where to go when a conversation is shown.
    public enum Place: Equatable, Sendable {
        case turn(UInt64)
        /// The beginning of the last turn, if there are several.
        case lastTurn
        /// Only for the beginning, or while the heights are known.
        case y(CGFloat)
        case reading(ReadingPlace)
        case end
    }

    /// Where the reader is, in what they read. The heights above it are not known when the
    /// conversation is opened another time.
    public struct ReadingPlace: Codable, Equatable, Sendable {
        public var turn: UInt64
        var part: String
        /// From the beginning of the part.
        var offset: Double
    }

    private final class Document: NSView {
        override var isFlipped: Bool { true }
    }

    /// What was asked, above all that scrolls.
    private final class Bubbles: NSView {
        weak var scrollView: NSScrollView?
        override var isFlipped: Bool { true }

        override func hitTest(_ point: NSPoint) -> NSView? {
            let view = super.hitTest(point)
            return view === self ? nil : view
        }

        override func scrollWheel(with event: NSEvent) { scrollView?.scrollWheel(with: event) }
    }

    private final class Slot {
        var block: ConversationBlock
        var height: CGFloat
        /// Whether the height is that of the content at this width, as far as known.
        var isMeasured = false
        /// Until when a new height comes from what was written, or from the reader.
        var growsUntil: ContinuousClock.Instant?
        var view: NSView?

        init(block: ConversationBlock, height: CGFloat) {
            self.block = block
            self.height = height
        }

        var isGrowing: Bool {
            block.isLive || growsUntil.map { ContinuousClock.now < $0 } ?? false
        }

        func grows() { growsUntil = .now + .seconds(1) }
    }

    /// Whose height is worth keeping for when the conversation is shown again.
    private struct Memory: Hashable {
        var turn: UInt64
        var part: ConversationBlock.Part
    }

    private enum Goal {
        case place(Place)
        case block(ConversationBlock.ID, below: CGFloat)
    }

    private struct Anchor {
        var id: ConversationBlock.ID
        var isEnd: Bool
        var offset: CGFloat
    }

    static let maxWidth: CGFloat = 760
    /// The room beside the text, in which a page draws shadows.
    static let side: CGFloat = 20
    /// The composer is wider than the cards, by as much on both sides.
    public static let composerShare: CGFloat = 1.18
    public static let maxComposerWidth = ((maxWidth - 2 * side) * composerShare).rounded()
    /// How near the end counts as there.
    static let nearEnd: CGFloat = 160

    public var actions = Actions()
    /// The reader or the app has scrolled.
    public var onScroll: ((CGFloat) -> Void)?
    /// How high all of it is, with the insets.
    public var onContentHeight: ((CGFloat) -> Void)?
    public private(set) var contentHeight: CGFloat = 0
    /// How far below the upper edge one begins to see the sheet of the newest answer or question, if there is one.
    public var onAnswerTop: ((CGFloat?) -> Void)?
    /// What answers and questions lie on, if there is no page below them. To be set before there is
    /// content: a card is wider with it, and has no glass of its own.
    public var sheet: ((SheetSurface) -> AnyView)? {
        didSet { change {} }
    }
    /// How far this view reaches below the glass of the composer, which blurs what goes there.
    public var underlap: CGFloat = 0 {
        didSet { change {} }
    }
    /// How much of the upper edge what scrolls out fades over.
    static let fade: CGFloat = 44
    /// The same at the lower edge, where all of it is below the composer.
    static let lowerFade: CGFloat = 24
    /// From the end of the answer to the composer.
    public nonisolated static let composerGap: CGFloat = 14
    let edges = CAGradientLayer()
    private let lowerEdge = CAGradientLayer()
    /// What was asked stays in sight. Of a long one there is no more than that, about three lines.
    static let keptHeight: CGFloat = 84
    /// How far this view goes on past its sheets at the sides, or the glass would lose its own shadow there.
    public var sideRoom: CGFloat = 0 {
        didSet {
            guard sideRoom != oldValue else { return }
            change { self.placeLayers() }
        }
    }
    /// How far it goes on above, where a bubble fades that is pushed out.
    public var topRoom: CGFloat = 0 {
        didSet {
            guard topRoom != oldValue else { return }
            change { self.placeLayers() }
        }
    }
    /// To be shown behind the sheets, `SheetShadows.margin` larger on each side.
    public let shadows = SheetShadows()
    /// Those of the bubbles, which fall on the answers too.
    let bubbleShadows = SheetShadows()
    public let pool: MarkdownPool

    let scrollView = NSScrollView()
    private let document = Document()
    /// Holds what scrolls, which fades at the edges.
    private let faded = NSView()
    private let bubbles = Bubbles()
    private let cards: CardContext
    private let copy: SharedCopy

    private var page = ConversationPage()
    private var slots: [Slot] = []
    private var tops: [CGFloat] = []
    private(set) var sheets: [SheetStack.Sheet] = []
    private(set) var sheetViews: [SheetView] = []
    /// How wide the bubbles are.
    private var promptWidths: [ConversationBlock.ID: CGFloat] = [:]
    private var memory: [Memory: (width: CGFloat, height: CGFloat)] = [:]
    private var topInset: CGFloat = 24
    private var bottomInset: CGFloat = 120
    /// See `setInsets`.
    private var changesHeight: CGFloat = 0
    /// Where a reader at the end was left when the composer got higher by a change on a card.
    private var leftAt: CGFloat?

    private var isChanging = false
    /// How many heights have turned out to be others, for tests.
    private(set) var corrections = 0
    private(set) var followsEnd = false
    /// Heights still come after the last word.
    private var writtenUntil: ContinuousClock.Instant?
    private var lastY: CGFloat = 0
    private var goal: Goal?
    private var found: (words: String, id: ConversationBlock.ID)?
    /// Only the last one that was asked for goes anywhere.
    private var finds = 0
    /// Where `gg` and `G` were pressed, and which of them is shown.
    private var jumps: [Jump] = []
    private var jump = 0
    private var gliding: (distance: CGFloat, done: CGFloat, start: TimeInterval)?
    private var link: CADisplayLink?
    private var isGliding = false
    private var observers: [any NSObjectProtocol] = []

    public init(assets: MarkdownAssets, look: PageLook, cards: CardContext, copy: SharedCopy) {
        pool = MarkdownPool(assets: assets, look: look)
        self.cards = cards
        self.copy = copy
        super.init(frame: .zero)
        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.automaticallyAdjustsContentInsets = false
        scrollView.verticalScrollElasticity = .allowed
        scrollView.horizontalScrollElasticity = .none
        scrollView.documentView = document
        faded.addSubview(scrollView)
        addSubview(faded)
        bubbles.scrollView = scrollView
        bubbles.addSubview(bubbleShadows)
        addSubview(bubbles)
        let clip = scrollView.contentView
        clip.postsBoundsChangedNotifications = true
        observers = [
            NotificationCenter.default.addObserver(
                forName: NSView.boundsDidChangeNotification, object: clip, queue: nil
            ) { [weak self] _ in MainActor.assumeIsolated { self?.scrolled() } },
            NotificationCenter.default.addObserver(
                forName: NSScrollView.didEndLiveScrollNotification, object: scrollView, queue: nil
            ) { [weak self] _ in MainActor.assumeIsolated { self?.gestureEnded() } },
        ]
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("never in a nib") }

    isolated deinit {
        for observer in observers { NotificationCenter.default.removeObserver(observer) }
    }

    override public var isFlipped: Bool { true }

    override public func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        pool.isInUse = window != nil
        if let window { pool.follow(window) }
        if window == nil { endGlide() }
    }

    public var hasScroller: Bool {
        get { scrollView.hasVerticalScroller }
        set { scrollView.hasVerticalScroller = newValue }
    }

    // MARK: Content

    /// Shows a page. `place` is for a conversation that was just opened; without it
    /// the reader stays where they are, unless they have just sent something. Any other turn can
    /// begin while they read further up.
    func show(_ page: ConversationPage, place: Place? = nil, hasSent: Bool = false) {
        let old = Dictionary(uniqueKeysWithValues: slots.map { ($0.block.id, $0) })
        if isWritten || page.blocks.contains(where: \.isLive) { writtenUntil = .now + .seconds(2) }
        if place != nil || hasSent {
            followsEnd = place == nil || place == .end
            goal = place.map(Goal.place)
        }
        if self.page.state.thread?.id != page.state.thread?.id || self.page.state.document != page.state.document {
            jumps = []
            jump = 0
            finds += 1
            found = nil
        }

        change {
            self.page = page
            var next: [Slot] = []
            for block in page.blocks {
                guard let slot = old[block.id] else {
                    next.append(self.slot(for: block))
                    continue
                }
                let before = slot.block
                slot.block = block
                if before.content != block.content {
                    slot.grows()
                    self.fill(slot)
                    // A page says it itself.
                    if !(slot.view is MarkdownPartView) { slot.isMeasured = false }
                } else if case .card = block.content {
                    // It also depends on the turns around it.
                    self.fill(slot)
                }
                next.append(slot)
            }
            let kept = Set(page.blocks.map(\.id))
            for slot in self.slots where !kept.contains(slot.block.id) {
                slot.view?.removeFromSuperview()
                self.promptWidths[slot.block.id] = nil
            }
            self.slots = next
        }
        // A turn that is still written and fits, or whose end was gone to.
        if place != nil, isAtEnd { followsEnd = true }
    }

    private func slot(for block: ConversationBlock) -> Slot {
        let width = contentWidth(of: block)
        if let key = memoryKey(block), let known = memory[key], known.width == width {
            return Slot(block: block, height: known.height)
        }
        return Slot(block: block, height: Self.guess(block, width: width))
    }

    private func memoryKey(_ block: ConversationBlock) -> Memory? {
        guard !block.isLive, let turn = block.turnId else { return nil }
        return Memory(turn: turn, part: block.id.part)
    }

    /// Only for what is far away.
    static func guess(_ block: ConversationBlock, width: CGFloat) -> CGFloat {
        switch block.content {
        case .markdown(let part, _):
            let perLine = max(20, (min(width, 720) / 7.8).rounded())
            return part.text.split(separator: "\n").reduce(CGFloat(0)) { sum, line in
                sum + (CGFloat(line.utf8.count) / perLine).rounded(.up) * 27 + 12
            }.rounded()
        case .card: return 260
        case .question: return 140
        case .prompt: return 40
        case .document: return 96
        default: return 24
        }
    }

    // MARK: Layout

    private var visible: NSRect { scrollView.contentView.bounds }
    private var endY: CGFloat { max(0, document.frame.height - visible.height) }
    private var columnWidth: CGFloat {
        guard sheet == nil else { return max(0, min(Self.maxWidth, bounds.width - 2 * sideRoom) - SheetStack.shift) }
        // The composer has this room at its sides, too.
        let sides = 2 * Self.side
        return min(Self.maxWidth, max(0, ((bounds.width - sides) / Self.composerShare).rounded() + sides))
    }

    /// In the middle of this view as the composer is, and not of what a scroll bar leaves.
    private func centered(_ width: CGFloat) -> CGFloat { ((bounds.width - width) / 2).rounded() }

    /// On sheets, an answer begins near the left edge, and what was asked ends near the right one.
    private func x(of block: ConversationBlock, _ width: CGFloat) -> CGFloat {
        guard sheet != nil else { return centered(width) }
        if case .prompt = block.content { return bounds.width - sideRoom - SheetStack.inset - width }
        return sideRoom + SheetStack.inset + ((columnWidth - width) / 2).rounded()
    }

    private func contentWidth(of block: ConversationBlock) -> CGFloat {
        guard sheet == nil else {
            // All of an answer has the left edge that its cards have.
            let inside = CardSegment.padding
            return switch block.content {
            case .card, .question: columnWidth
            case .prompt: min(columnWidth, Self.maxWidth - 2 * Self.side)
            case .markdown: max(1, columnWidth - 2 * (inside - Self.side))
            default: max(1, columnWidth - 2 * inside)
            }
        }
        // A page has its own margin.
        if case .markdown = block.content { return columnWidth }
        return max(1, columnWidth - 2 * Self.side)
    }

    /// The parts of the window that something else covers.
    /// `changesHeight` is what of the composer is about changes on a card. While that changes, the reader
    /// is using the card, and what is in sight stays where it is, also at the end.
    public func setInsets(top: CGFloat, bottom: CGFloat, changesHeight: CGFloat = 0) {
        let follows = self.changesHeight == changesHeight
        self.changesHeight = changesHeight
        if !follows { (goal, writtenUntil) = (nil, nil) }
        guard topInset != top || bottomInset != bottom else { return }
        let y = visible.minY
        // Exactly, or the text would jump by what is missing. Without a size it is at its end, wherever
        // it is.
        let wasAtEnd = (endY - y <= 1 || leftAt == y) && !slots.isEmpty && !bounds.isEmpty
        leftAt = wasAtEnd && !follows ? y : nil
        change {
            self.topInset = top
            self.bottomInset = bottom
            self.scrollView.scrollerInsets = NSEdgeInsets(top: top, left: 0, bottom: bottom, right: 0)
        } then: {
            // What is read goes down with the bar above it.
            wasAtEnd && follows ? self.endY : self.goal == nil ? y : nil
        }
    }

    private func placeLayers() {
        bubbles.frame = bounds
        bubbleShadows.frame = NSRect(x: sideRoom, y: topRoom, width: bounds.width - 2 * sideRoom, height: bounds.height - topRoom)
            .insetBy(dx: -SheetShadows.margin, dy: -SheetShadows.margin)
        faded.frame = NSRect(x: 0, y: topRoom, width: bounds.width, height: max(0, bounds.height - topRoom))
        scrollView.frame = faded.bounds
    }

    override public func setFrameSize(_ size: NSSize) {
        guard size != bounds.size else { return super.setFrameSize(size) }
        let width = columnWidth
        change {
            super.setFrameSize(size)
            self.placeLayers()
            guard self.columnWidth != width, self.columnWidth > 0 else { return }
            if width == 0 {
                self.slots = self.slots.map { slot in
                    slot.view?.removeFromSuperview()
                    return self.slot(for: slot.block)
                }
                return
            }
            for slot in self.slots {
                if case .markdown = slot.block.content { slot.height = (slot.height * width / self.columnWidth).rounded() }
                slot.isMeasured = false
            }
        }
    }

    /// The one way in which anything moves. `target` is asked again after every round
    /// of layout.
    private func change(_ work: () -> Void, then target: () -> CGFloat? = { nil }) {
        if isChanging { return work() }
        isChanging = true
        let anchors = self.anchors()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        work()
        let follows = followsEnd && isWritten
        var laidOut = corrections
        layOut()
        func settle() {
            if let y = target() {
                scroll(toY: y)
            } else if follows {
                scroll(toY: endY)
            } else if let y = goal.flatMap({ self.y(of: $0) }) {
                scroll(toY: y)
            } else {
                hold(anchors)
            }
        }
        settle()
        // What comes near is measured, which moves the rest. Each round measures
        // something or is the last one. A view can also say its height while it is placed,
        // but must not keep us here if it never makes up its mind.
        var rounds = 0
        while mountNear() || (corrections != laidOut && rounds < 8) {
            laidOut = corrections
            rounds += 1
            layOut()
            settle()
        }
        placeSheets()
        CATransaction.commit()
        isChanging = false
        lastY = visible.minY
        place()
        releaseUnseenCard()
    }

    private var isWritten: Bool {
        page.blocks.contains { $0.isLive } || writtenUntil.map { ContinuousClock.now < $0 } ?? false
    }

    private func layOut() {
        let height: CGFloat
        if sheet == nil {
            tops = []
            tops.reserveCapacity(slots.count)
            var y = topInset
            for slot in slots {
                y += slot.block.gap
                tops.append(y)
                y += slot.height
            }
            height = y + bottomInset
            sheets = []
        } else {
            let stack = SheetStack(
                slots.map { .init(kind: $0.block.kind, turn: $0.block.id.item, gap: $0.block.gap, height: $0.height) },
                padding: .init(top: topInset, bottom: bottomInset)
            )
            (tops, sheets, height) = (stack.tops, stack.sheets, stack.height)
        }
        if contentHeight != height {
            contentHeight = height
            onContentHeight?(contentHeight)
        }
        let size = NSSize(width: scrollView.contentSize.width, height: max(contentHeight + underlap, visible.height))
        if document.frame.size != size { document.setFrameSize(size) }
        for index in slots.indices {
            if let view = slots[index].view { place(view, at: index) }
        }
        // No display pass tells an unseen scroll view that its document grew.
        scrollView.reflectScrolledClipView(scrollView.contentView)
    }

    private func place(_ view: NSView, at index: Int) {
        let width = contentWidth(of: slots[index].block)
        let (y, height) = span(of: index)
        var frame = NSRect(x: x(of: slots[index].block, width), y: y, width: width, height: height)
        if view.superview === bubbles, let bubble = view as? HostedBlock {
            frame.origin.y -= visible.minY
            bubble.limit = height < slots[index].height ? .init(height: height, from: excess(of: index)) : nil
            bubble.hitWidth = promptWidths[slots[index].block.id] ?? 0
            bubble.alphaValue = Self.strength(of: frame)
            frame.origin.y += topRoom
        }
        if view.frame != frame { view.frame = frame }
    }

    /// Where a block is. What was asked stays at the upper edge as long as its answer is there, and
    /// goes when the next turn pushes it out. A long one gets lower on the way, from its end on. One that is
    /// higher than there is room scrolls until its end can be read.
    private func span(of index: Int) -> (y: CGFloat, height: CGFloat) {
        let top = tops[index], full = slots[index].height, edge = visible.minY
        guard sheet != nil, slots[index].block.kind == .prompt, edge > top + excess(of: index) else { return (top, full) }
        let height = max(min(full, Self.keptHeight), full - (edge - top))
        return (min(edge, nextTop(after: index) - SheetStack.gap - height), height)
    }

    /// How much of what was asked does not fit above the composer.
    private func excess(of index: Int) -> CGFloat { max(0, slots[index].height - max(Self.keptHeight, lowerY - bottomInset)) }

    /// Where the composer begins, or this view ends.
    private var lowerY: CGFloat { underlap > 0 ? visible.height - underlap + Self.composerGap : visible.height }

    private func nextTop(after index: Int) -> CGFloat {
        var low = 0
        var high = sheets.count
        while low < high {
            let middle = (low + high) / 2
            if sheets[middle].blocks.lowerBound <= index { low = middle + 1 } else { high = middle }
        }
        let turn = slots[index].block.id.item
        return sheets[low...].first { slots[$0.blocks.lowerBound].block.id.item != turn }?.top ?? .infinity
    }

    /// What is gone to must not be below what was asked.
    private func keptRoom(of id: ConversationBlock.ID) -> CGFloat {
        guard sheet != nil, id.part != .prompt, let asked = slots.first(where: { $0.block.id.item == id.item && $0.block.kind == .prompt })
        else { return 0 }
        return min(asked.height, Self.keptHeight) + SheetStack.gap - topInset
    }

    /// What was asked in the turn at the upper edge, if it is kept there.
    private var keptIndex: Int? {
        guard sheet != nil, !slots.isEmpty, tops.count == slots.count else { return nil }
        let edge = visible.minY
        guard let index = slots[...min(first(below: edge), slots.count - 1)].indices.last(where: {
            slots[$0].block.kind == .prompt && tops[$0] < edge
        }) else { return nil }
        let (y, height) = span(of: index)
        return y + height > edge ? index : nil
    }

    /// Glass for what is in sight.
    private func placeSheets() {
        guard let sheet else {
            for view in sheetViews { view.removeFromSuperview() }
            sheetViews = []
            bubbles.layer?.mask = nil
            fadePage()
            bubbleShadows.show([])
            return shadows.show([])
        }
        let visible = visible
        guard !visible.isEmpty else { return }
        for index in slots.indices where slots[index].block.kind == .prompt {
            if let view = slots[index].view { place(view, at: index) }
        }
        func bubble(_ index: Int) -> NSRect? {
            guard let width = promptWidths[slots[index].block.id] else { return nil }
            let (y, height) = span(of: index)
            return NSRect(x: bounds.width - sideRoom - SheetStack.inset - width, y: y, width: width, height: height)
        }
        let kept = keptIndex, keptFrame = kept.flatMap(bubble)?.offsetBy(dx: -visible.minX, dy: -visible.minY)
        // An answer goes a little way below it.
        let end = keptFrame?.maxY ?? 0
        let fade = max(Self.fade, end + 2), gone = max(0, end - 30)
        let faded = fade * min(1, kept.map { (visible.minY - tops[$0]) / SheetStack.gap } ?? visible.minY / fade)
        // Where it begins to fade in and no lower, or the eyes would be among the words.
        let seenFrom = gone * faded / fade
        onAnswerTop?(sheets[(sheets.lastIndex(where: \.isPrompt).map { $0 + 1 } ?? 0)...].first.map { max(seenFrom, $0.top - visible.minY) })
        let lower = lowerY
        // What was asked and a question of Computer have their glass themselves.
        var frames: [(NSRect, isPrompt: Bool, isOwn: Bool)] = []
        for part in sheets {
            if part.isPrompt, part.blocks.lowerBound == kept {
                if let frame = bubble(part.blocks.lowerBound) { frames.append((frame, true, true)) }
                continue
            }
            guard let shown = SheetStack.shown(part, in: visible.minY...visible.maxY) else { continue }
            var frame = NSRect(x: sideRoom + SheetStack.inset, y: shown.lowerBound, width: columnWidth, height: shown.upperBound - shown.lowerBound)
            if part.isPrompt {
                guard part.blocks.lowerBound > kept ?? -1, let own = bubble(part.blocks.lowerBound) else { continue }
                frame = own
            }
            frames.append((frame, part.isPrompt, part.isPrompt || part.isQuestion))
        }
        fadeEdges(faded, from: gone, to: fade, below: lower, height: visible.height)
        let glass = frames.filter { !$0.isOwn }
        while sheetViews.count < glass.count {
            let view = SheetView(rootView: sheet(.answer))
            document.addSubview(view, positioned: .below, relativeTo: nil)
            sheetViews.append(view)
        }
        while sheetViews.count > glass.count { sheetViews.removeLast().removeFromSuperview() }
        for (view, part) in zip(sheetViews, glass) where view.frame != part.0 { view.frame = part.0 }
        let area = CGRect(x: 0, y: min(faded, lower), width: visible.width - 2 * sideRoom, height: max(0, lower - faded))
        func seen(_ isPrompt: Bool) -> [CGRect] {
            frames.filter { $0.isPrompt == isPrompt }.map { $0.0.offsetBy(dx: -visible.minX - sideRoom, dy: -visible.minY) }
        }
        shadows.show(seen(false), in: area)
        let asked = seen(true)
        bubbleShadows.show(
            asked, radius: SheetSurface.bubble.radius, strengths: asked.map { Float(Self.strength(of: $0)) },
            in: CGRect(x: 0, y: -10_000, width: area.width, height: 10_000 + lower)
        )
    }

    /// What scrolls out of a page is gone before it gets to the title, and just below the edge of the composer, or its
    /// words would be read through the glass.
    private func fadePage() {
        let height = visible.height
        guard topInset >= Self.pageFade.upperBound, height > 0 else {
            faded.layer?.mask = nil
            return
        }
        faded.wantsLayer = true
        if faded.layer?.mask !== edges { faded.layer?.mask = edges }
        edges.frame = CGRect(origin: .zero, size: faded.bounds.size)
        let (clear, full) = (NSColor.clear.cgColor, NSColor.black.cgColor)
        // Without a composer there is nothing that it would go behind.
        edges.colors = [clear, full, full, bottomInset > 60 ? clear : full]
        let lower = height - bottomInset
        edges.locations = [Self.pageFade.lowerBound, Self.pageFade.upperBound, lower + 6, lower + 34]
            .map { NSNumber(value: Double($0 / height)) }
        let isUpsideDown = faded.layer?.contentsAreFlipped() == false
        edges.startPoint = CGPoint(x: 0.5, y: isUpsideDown ? 1 : 0)
        edges.endPoint = CGPoint(x: 0.5, y: isUpsideDown ? 0 : 1)
    }

    /// Below the title of the window.
    private static let pageFade: ClosedRange<CGFloat> = 44...74

    /// Nothing ends at a line: above, it fades as soon as something has scrolled out, and below, from
    /// the edge of the composer on. Nothing that is not behind it fades.
    private func fadeEdges(_ faded: CGFloat, from gone: CGFloat, to fade: CGFloat, below lower: CGFloat, height: CGFloat) {
        for (view, mask) in [(self.faded, edges), (bubbles, lowerEdge)] {
            view.wantsLayer = true
            if view.layer?.mask !== mask { view.layer?.mask = mask }
            mask.frame = CGRect(origin: .zero, size: view.bounds.size)
        }
        let top = NSColor.black.withAlphaComponent(1 - faded / fade).cgColor
        let full = NSColor.black.cgColor
        edges.colors = [top, full, full, underlap > 0 ? NSColor.clear.cgColor : full]
        edges.locations = [gone / height, fade / height, lower / height, (lower + Self.lowerFade) / height].map { NSNumber(value: Double(min(1, $0))) }
        // A bubble that is pushed out has the room above for that.
        lowerEdge.colors = [topRoom > 0 ? NSColor.clear.cgColor : full, full] + (edges.colors?.suffix(2) ?? [])
        lowerEdge.locations = [0, topRoom, topRoom + lower, topRoom + lower + Self.lowerFade].map {
            NSNumber(value: Double(min(1, $0 / (topRoom + height))))
        }
        for (view, mask) in [(self.faded, edges), (bubbles, lowerEdge)] {
            let isUpsideDown = view.layer?.contentsAreFlipped() == false
            mask.startPoint = CGPoint(x: 0.5, y: isUpsideDown ? 1 : 0)
            mask.endPoint = CGPoint(x: 0.5, y: isUpsideDown ? 0 : 1)
        }
    }

    /// Of a bubble that is pushed out.
    private static func strength(of bubble: CGRect) -> CGFloat {
        max(0, min(1, bubble.maxY / max(1, min(bubble.height, keptHeight))))
    }

    private func scroll(toY y: CGFloat) {
        let y = max(0, min(y, endY))
        guard abs(y - visible.minY) > 0.001 else { return }
        scrollView.contentView.scroll(to: NSPoint(x: 0, y: y))
        scrollView.reflectScrolledClipView(scrollView.contentView)
    }

    /// The index of the first block that ends below `y`.
    private func first(below y: CGFloat) -> Int {
        var low = 0
        var high = slots.count
        while low < high {
            let middle = (low + high) / 2
            if tops[middle] + slots[middle].height <= y { low = middle + 1 } else { high = middle }
        }
        return low
    }

    /// The places to hold, the best one first. More than one, as a block can go.
    private func anchors() -> [Anchor] {
        guard tops.count == slots.count else { return [] }
        // Reading begins below the title bar.
        let reading = visible.minY + topInset
        var anchors: [Anchor] = []
        for index in first(below: reading)..<slots.count {
            let slot = slots[index]
            let top = tops[index]
            if top > visible.maxY, !anchors.isEmpty { break }
            let isEnd = top < reading - 1 && !slot.isGrowing
            anchors.append(Anchor(
                id: slot.block.id, isEnd: isEnd, offset: (isEnd ? top + slot.height : top) - visible.minY
            ))
        }
        return anchors
    }

    private func hold(_ anchors: [Anchor]) {
        for anchor in anchors {
            guard let index = slots.firstIndex(where: { $0.block.id == anchor.id }) else { continue }
            // Exactly where the reader is, also beyond the end while it bounces.
            let y = tops[index] + (anchor.isEnd ? slots[index].height : 0) - anchor.offset
            if abs(y - visible.minY) > 0.01 { scroll(toY: y) }
            return
        }
        scroll(toY: visible.minY)
    }

    // MARK: Views

    /// Gives a view to what is near the visible area. True if a height has changed.
    private func mountNear() -> Bool {
        guard bounds.width > 0, bounds.height > 0 else { return false }
        let near = visible.insetBy(dx: 0, dy: -visible.height)
        let far = visible.insetBy(dx: 0, dy: -3 * visible.height)
        var changed = false
        let kept = keptIndex
        for index in slots.indices {
            let slot = slots[index]
            let top = tops[index]
            let bottom = top + slot.height
            if index != kept, bottom < near.minY || top > near.maxY {
                // Parts of Markdown stay: they are empty without a page, and know how
                // far the reader has moved a wide table.
                if bottom < far.minY || top > far.maxY, let view = slot.view, !(view is MarkdownPartView), !holdsInput(slot) {
                    view.removeFromSuperview()
                    slot.view = nil
                }
                continue
            }
            if slot.view == nil {
                let view = makeView(for: slot)
                slot.view = view
                (sheet != nil && slot.block.kind == .prompt ? bubbles : document).addSubview(view)
                place(view, at: index)
                fill(slot)
            }
            guard !slot.isMeasured, let view = slot.view, !(view is MarkdownPartView) else { continue }
            slot.isMeasured = true
            let width = contentWidth(of: slot.block)
            let height = (view as? CardSegment)?.height(forWidth: width) ?? (view as? HostedBlock)?.height(forWidth: width)
            if let height, setHeight(height, of: slot) { changed = true }
        }
        return changed
    }

    /// Typed text and the focus would go with the view.
    private func holdsInput(_ slot: Slot) -> Bool {
        if case .question = slot.block.content { return true }
        guard let view = slot.view, let focus = window?.firstResponder as? NSView else { return false }
        return focus.isDescendant(of: view)
    }

    private func makeView(for slot: Slot) -> NSView {
        let id = slot.block.id
        switch slot.block.content {
        case .markdown:
            let view = MarkdownPartView(frame: .zero)
            view.onHeight = { [weak self, weak slot] height in
                if let slot { self?.report(height, of: slot) }
            }
            view.onAction = { [weak self, weak slot] action in
                if case .details = action { slot?.grows() }
                self?.actions.part(id.item, action)
            }
            return view
        case .card(let widget, let turn):
            let view = CardSegment(key: CardKey(turn: turn.cardTurn, card: widget.id), context: cards)
            view.onHeight = { [weak self, weak slot] height in
                if let slot { self?.report(height, of: slot, byReader: true) }
            }
            return view
        default:
            let view = HostedBlock()
            view.onHeight = { [weak self, weak slot] height in
                if let slot { self?.report(height, of: slot, byReader: true) }
            }
            return view
        }
    }

    private func fill(_ slot: Slot) {
        guard let view = slot.view else { return }
        let key = slot.block.id.item
        switch slot.block.content {
        case .markdown(let part, let state):
            (view as? MarkdownPartView)?.show(part, state: state)
        case .card(let widget, let turn):
            (view as? CardSegment)?.show(widget, in: turn, of: page.state, isAnswering: page.isAnswering, isOnSheet: sheet != nil)
        case .prompt(let turn):
            guard let sheet else { return host(view, TurnPrompt(turn: turn, copy: copy)) }
            let id = slot.block.id
            host(view, TurnPrompt(turn: turn, copy: copy, glass: sheet(.bubble)) { [weak self] width in
                guard let self, self.promptWidths[id] != width else { return }
                self.promptWidths[id] = width
                self.change {}
            })
        case .steps(let notes, let label, let isOpen):
            host(view, TurnSteps(
                notes: notes, label: label, isOpen: isOpen, toggle: { [weak self] in self?.actions.toggleSteps(key) }, copy: copy
            ))
        case .question(let question):
            host(view, TurnQuestion(
                question: question, glass: sheet?(.question), answer: { [weak self] in await self?.actions.answer(key, $0) }, copy: copy
            ))
        case .banners(let turn):
            host(view, TurnBanners(turn: turn, copy: copy))
        case .queue(let messages, let canNudge):
            host(view, TurnQueue(
                messages: messages, canNudge: canNudge, act: { [weak self] in self?.actions.queue($0, $1) }, copy: copy
            ))
        case .footer(let turn, let showsInfo):
            host(view, TurnFooter(
                turn: turn, showsInfo: showsInfo, copyAnswer: { [weak self] in self?.actions.copyAnswer(key) },
                copy: copy, hasLine: sheet != nil,
                aloud: aloud, readAloud: { [weak self] in self?.actions.readAloud(key) }
            ))
        case .document(let document):
            host(view, DocumentHead(document: document))
        case .notice(let notice):
            host(view, TurnNotice(notice: notice, copy: copy))
        }
    }

    private func host(_ view: NSView, _ content: some View) {
        (view as? HostedBlock)?.show(AnyView(content.themeColor(cards.accent)))
    }

    /// Another accent, which the views do not ask for.
    public func accentChanged() {
        for slot in slots { fill(slot) }
    }

    private func setHeight(_ height: CGFloat, of slot: Slot) -> Bool {
        if let key = memoryKey(slot.block) { memory[key] = (contentWidth(of: slot.block), height) }
        guard abs(height - slot.height) > 0.01 else { return false }
        slot.height = height
        corrections += 1
        return true
    }

    /// A view says that its content is not as high as its frame.
    private func report(_ height: CGFloat, of slot: Slot, byReader: Bool = false) {
        guard slots.contains(where: { $0 === slot }) else { return }
        if byReader, slot.isMeasured { slot.grows() }
        change {
            _ = self.setHeight(height, of: slot)
            slot.isMeasured = true
        }
    }

    // MARK: Scrolling

    private var isAtEnd: Bool { endY - visible.minY <= Self.nearEnd }

    private func scrolled() {
        guard !isChanging, abs(visible.minY - lastY) > 0.001 else { return }
        if !isGliding { endGlide() }
        let y = visible.minY
        // Both can be true near the end; there the direction decides.
        if y < lastY - 0.5 { followsEnd = false } else if isAtEnd { followsEnd = true }
        // Following would jump over the last points of the gesture.
        let follows = followsEnd
        followsEnd = false
        goal = nil
        change {}
        followsEnd = follows
        lastY = visible.minY
        onScroll?(visible.minY)
    }

    private func gestureEnded() {
        if followsEnd { change {} }
    }

    /// Pages for what is near.
    private func place() {
        let near = visible.insetBy(dx: 0, dy: -max(visible.height, 1_600))
        let parts = slots.compactMap { slot -> MarkdownPartView? in
            guard let view = slot.view as? MarkdownPartView, view.frame.maxY >= near.minY, view.frame.minY <= near.maxY else { return nil }
            return view
        }
        pool.place(parts, visible: visible)
    }

    private func y(of place: Place) -> CGFloat {
        func top(_ key: Int?) -> CGFloat {
            // The first turn also shows what stands above it.
            guard let key, key != page.state.items.first?.key,
                  let index = slots.firstIndex(where: { $0.block.id.item == key }) else { return 0 }
            // The question before is out of sight then.
            return tops[index] - (sheet == nil ? topInset : SheetStack.gap)
        }
        switch place {
        case .y(let y): return y
        case .reading(let place):
            guard let index = slots.firstIndex(where: { $0.block.turnId == place.turn && $0.block.id.part.name == place.part }) else {
                return top(page.state.key(ofTurn: place.turn) ?? page.state.items.last?.key)
            }
            return tops[index] - topInset + place.offset
        case .end: return endY
        case .lastTurn: return top(page.state.items.last?.key)
        case .turn(let id): return top(page.state.key(ofTurn: id))
        }
    }

    public var readingPlace: ReadingPlace? {
        let reading = visible.minY + topInset
        for index in first(below: reading)..<slots.count {
            guard let turn = slots[index].block.turnId else { continue }
            return ReadingPlace(turn: turn, part: slots[index].block.id.part.name, offset: reading - tops[index])
        }
        return nil
    }

    private func y(of goal: Goal) -> CGFloat? {
        switch goal {
        case .place(let place): y(of: place)
        case .block(let id, let below): slots.firstIndex { $0.block.id == id }.map { tops[$0] - topInset - below }
        }
    }

    public func scroll(to place: Place) {
        endGlide()
        followsEnd = place == .end
        goal = .place(place)
        change {}
        onScroll?(visible.minY)
    }

    /// With the keys of Vim. `isRepeat` is for a key that is held.
    public func scroll(by action: String, isRepeat: Bool = false) {
        let page = max(120, (visible.height - topInset - bottomInset - underlap) / 2)
        let distance: CGFloat
        switch action {
        case "down": distance = 64
        case "up": distance = -64
        case "line_down": distance = 36
        case "line_up": distance = -36
        case "half_down": distance = page
        case "half_up": distance = -page
        case "top":
            noteJump()
            return scroll(to: .y(0))
        case "bottom":
            noteJump()
            return scroll(to: .end)
        case "jump_back": return goBack()
        case "jump_forward": return goForward()
        default: return
        }
        if action.hasPrefix("line") {
            endGlide()
            scroll(toY: visible.minY + distance)
        } else {
            glide(by: distance, isRepeat: isRepeat)
        }
    }

    // MARK: Gliding

    static let glideTime: TimeInterval = 0.09

    /// What is still to go, not where to: the text above can change its height on the way.
    private func glide(by distance: CGFloat, isRepeat: Bool) {
        let ahead = gliding.map { $0.distance * (1 - $0.done) } ?? 0
        var distance = ahead + distance
        // A key that is held repeats faster than this ends, and it has to stop when the key does.
        if isRepeat {
            let limit = abs(distance - ahead) * 2.5
            distance = min(max(distance, -limit), limit)
        }
        distance = max(-visible.minY, min(distance, endY - visible.minY))
        guard isSeen, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else {
            return move(by: distance)
        }
        gliding = (distance, 0, CACurrentMediaTime())
        if link == nil {
            let link = displayLink(target: self, selector: #selector(step))
            link.add(to: .main, forMode: .common)
            self.link = link
        }
    }

    /// Nothing calls back in a window that is not on a screen.
    private var isSeen: Bool { window.map { $0.isVisible && NSScreen.screens.contains { $0.frame.intersects(self.window!.frame) } } ?? false }

    @objc private func step(_ link: CADisplayLink) {
        guard let glide = gliding else { return endGlide() }
        let time = min(1, max(0, (link.targetTimestamp - glide.start) / Self.glideTime))
        let done = 1 - pow(1 - time, 3)
        gliding?.done = done
        move(by: glide.distance * (done - glide.done))
        if time >= 1 { endGlide() }
    }

    /// As if by hand, so that going up lets go of the end.
    private func move(by distance: CGFloat) {
        isGliding = true
        scroll(toY: visible.minY + distance)
        isGliding = false
    }

    private func endGlide() {
        link?.invalidate()
        (link, gliding) = (nil, nil)
    }

    // MARK: Jumping

    /// A place in what is read, as the heights above it are not all known.
    private struct Jump {
        var id: ConversationBlock.ID
        var below: CGFloat
    }

    private var here: Jump? {
        let index = min(first(below: visible.minY + topInset), slots.count - 1)
        guard index >= 0, tops.count == slots.count else { return nil }
        return Jump(id: slots[index].block.id, below: tops[index] - topInset - visible.minY)
    }

    private func isSame(_ a: Jump, _ b: Jump) -> Bool {
        guard let a = y(of: .block(a.id, below: a.below)), let b = y(of: .block(b.id, below: b.below)) else { return false }
        return abs(a - b) < 24
    }

    /// Where the reader is, before they go far away.
    private func noteJump() {
        guard let here else { return }
        jumps.removeSubrange(min(jump, jumps.count)...)
        if jumps.last.map({ !isSame($0, here) }) ?? true { jumps.append(here) }
        if jumps.count > 100 { jumps.removeFirst() }
        jump = jumps.count
    }

    private func goBack() {
        if jump == jumps.count, let here, let last = jumps.last {
            // To come back here.
            if isSame(last, here) { jump -= 1 } else { jumps.append(here) }
            if jumps.count > 100 {
                jumps.removeFirst()
                jump -= 1
            }
        }
        guard jump > 0 else { return }
        jump -= 1
        go(to: jumps[jump])
    }

    private func goForward() {
        guard jump < jumps.count - 1 else { return }
        jump += 1
        go(to: jumps[jump])
    }

    private func go(to jump: Jump) {
        endGlide()
        followsEnd = false
        goal = .block(jump.id, below: jump.below)
        change {}
        onScroll?(visible.minY)
    }

    // MARK: Keys and finding

    /// The card in which something has the focus.
    public var focusedCard: CardSegment? {
        guard let focus = window?.firstResponder as? NSView else { return nil }
        return slots.lazy.compactMap { $0.view as? CardSegment }.first { focus.isDescendant(of: $0) }
    }

    /// Takes the focus from a card, for the keys to be those of the conversation again. Who types there goes
    /// on typing.
    public func releaseCard() {
        if focusedCard != nil, !(window?.firstResponder is NSText) { window?.makeFirstResponder(nil) }
    }

    /// What has the keys has to be seen: a control on a card, and not only some other part of that.
    private func releaseUnseenCard() {
        guard let focus = window?.firstResponder as? NSView, focus.isDescendant(of: document) else { return }
        var seen = visible
        let top = max(topInset, keptIndex.map { span(of: $0) }.map { $0.y + $0.height - visible.minY } ?? 0)
        seen.origin.y += top
        seen.size.height -= top + bottomInset + underlap
        if seen.height > 0, !focus.convert(focus.bounds, to: document).intersects(seen) { releaseCard() }
    }

    /// The keys with which macOS scrolls. The pages do not: each is as high as what it shows. False if
    /// the key is not one of them, or is for what has the focus.
    public func scroll(byKey key: UInt16, shift: Bool) -> Bool {
        let focus = window?.firstResponder as? NSView
        // Nothing on a card that is not text has a use for these.
        let isOfPages = [121, 116, 115, 119].contains(key) && focusedCard != nil
        guard isOfPages || focus == nil || pool.hasFocus || focus === scrollView || focus === self || focus === window?.contentView else { return false }
        let step = max(120, visible.height - topInset - bottomInset - underlap - 40)
        switch key {
        case 125: scroll(toY: visible.minY + 40)
        case 126: scroll(toY: visible.minY - 40)
        case 121: scroll(toY: visible.minY + step)
        case 116: scroll(toY: visible.minY - step)
        case 115: scroll(to: .y(0))
        case 119: scroll(to: .end)
        case 49:
            let distance = shift ? -step : step
            guard pool.hasFocus else {
                scroll(toY: visible.minY + distance)
                return true
            }
            Task {
                // A button or a fold that has the focus is used with it.
                if await self.pool.hasFocusedControl() { return }
                self.scroll(toY: self.visible.minY + distance)
            }
        default: return false
        }
        return true
    }

    /// Goes to the next of these words, from those that were found last or from what is in
    /// sight, and marks them. In a card or a prompt it goes to the top of it.
    public func find(_ words: String, backwards: Bool = false, caseSensitive: Bool = false) async -> Bool {
        let options: String.CompareOptions = caseSensitive ? [] : [.caseInsensitive, .diacriticInsensitive]
        func hits() -> [Int] { slots.indices.filter { slots[$0].block.text.range(of: words, options: options) != nil } }
        guard !hits().isEmpty else { return false }
        let wanted = "\(words)\(caseSensitive)"
        func last() -> Int? {
            found?.words == wanted ? found.flatMap { found in slots.firstIndex { $0.block.id == found.id } } : nil
        }
        finds += 1
        let this = finds
        if let part = last().flatMap({ slots[$0].view }) as? MarkdownPartView {
            let next = await part.select(words, backwards: backwards, caseSensitive: caseSensitive, anew: false)
            guard this == finds else { return true }
            if let next { return go(to: next, in: part) }
        }
        // Asked for only now: the page can have become another one meanwhile.
        let (hits, last) = (hits(), last())
        guard !hits.isEmpty else { return false }
        let from = first(below: visible.minY + topInset)
        let hit = if backwards {
            hits.last { $0 < last ?? from } ?? hits[hits.count - 1]
        } else {
            hits.first { hit in last.map { hit > $0 } ?? (hit >= from) } ?? hits[0]
        }
        let id = slots[hit].block.id
        found = (wanted, id)
        followsEnd = false
        goal = .block(id, below: 24 + keptRoom(of: id))
        change {}
        onScroll?(visible.minY)
        await pool.deselect()
        for _ in 0..<40 {
            // Unless the reader has gone on.
            guard this == finds, goal != nil, let slot = slots.first(where: { $0.block.id == id }),
                  let part = slot.view as? MarkdownPartView else { return true }
            if let first = await part.select(words, backwards: backwards, caseSensitive: caseSensitive, anew: true) {
                return this == finds && goal != nil ? go(to: first, in: part) : true
            }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return true
    }

    /// Not at the top, so that one sees where one is.
    private func go(to words: CGRect, in part: MarkdownPartView) -> Bool {
        guard let slot = slots.first(where: { $0.view === part }) else { return true }
        followsEnd = false
        goal = .block(slot.block.id, below: ((visible.height - topInset - bottomInset - underlap) / 3 - words.minY).rounded())
        change {}
        onScroll?(visible.minY)
        return true
    }

    public func endFind() {
        finds += 1
        found = nil
        Task { await pool.deselect() }
    }

    /// Goes to a footnote, whose part may have no page yet.
    func showFootnote(_ label: String, in id: ConversationBlock.ID) {
        followsEnd = false
        goal = .block(id, below: keptRoom(of: id))
        change {}
        Task { [weak self] in
            for _ in 0..<40 {
                // Unless the reader has gone on.
                guard let self, self.goal != nil, let index = self.slots.firstIndex(where: { $0.block.id == id }) else { return }
                if let part = self.slots[index].view as? MarkdownPartView, let rect = await part.rect(ofFootnote: label) {
                    self.goal = .block(id, below: 40 + self.keptRoom(of: id) - rect.minY)
                    return self.change {}
                }
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }

    // MARK: For tests

    var blocks: [ConversationBlock] { slots.map(\.block) }

    /// Where the views of the blocks in sight are in the window, from the top.
    var seen: [ConversationBlock.ID: CGFloat] {
        var seen: [ConversationBlock.ID: CGFloat] = [:]
        for slot in slots {
            guard let view = slot.view, view.frame.intersects(visible) else { continue }
            seen[slot.block.id] = view.frame.minY - visible.minY
        }
        return seen
    }

    /// The parts in sight that have not been painted.
    var blank: Int {
        slots.filter { slot in
            guard let view = slot.view as? MarkdownPartView else { return false }
            let part = view.frame.intersection(visible)
            return part.height >= 1 && !view.isPainted(in: view.convert(part, from: document))
        }.count
    }

    func view(of id: ConversationBlock.ID) -> NSView? { slots.first { $0.block.id == id }?.view }
}

extension ConversationItem {
    var isLive: Bool {
        if case .turn(let turn) = self { turn.stream != nil } else { false }
    }
}

extension ConversationState {
    func key(ofTurn id: UInt64) -> Int? {
        items.first { if case .turn(let turn) = $0 { turn.turn.turnId == id } else { false } }?.key
    }
}

extension ConversationTurn {
    /// Whose card it is, also while the turn has no id.
    var cardTurn: CardKey.Turn {
        if let id = turn.turnId { .id(id) } else { .local(localId ?? "key-\(key)") }
    }
}
