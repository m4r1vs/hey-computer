import AppKit

/// Shows one part of an answer. Cheap by itself: the web views come from the
/// pool, and only while the part is near the visible area.
///
/// The owner gives it a frame, with the height it remembers or guesses, and
/// changes the frame when `onHeight` says so, in one transaction with all that
/// moves with it. Parts of one answer go without a gap below each other: each
/// page draws the space above it.
@MainActor
public final class MarkdownPartView: NSView {
    public private(set) var part: MarkdownPart?
    public private(set) var state = PartState()

    /// The page has measured a height that is not that of the frame. It measures
    /// at every mount and after every change.
    public var onHeight: ((CGFloat) -> Void)?
    public var onAction: ((PartAction) -> Void)?

    /// Shadows reach out of the first and the last block.
    static let bleed: CGFloat = 16

    /// At the sides, as in `markdown.css`.
    static let margin: CGFloat = 20

    /// WebKit paints the whole of a view, so a part with one very long block,
    /// which nothing can cut, is shown by several: each has all of the part and
    /// shows a stretch of it.
    nonisolated static let stretch: CGFloat = 3_000

    /// A page and the stretch it shows.
    private final class Mounted {
        let page: MarkdownPage
        let generation: Int
        var isPainted = false
        /// How far down it shows the part. More than its stretch while the page
        /// for the next one has not painted yet.
        var reach: CGFloat = 0

        init(page: MarkdownPage, generation: Int) {
            self.page = page
            self.generation = generation
        }
    }

    private var mounted: [Int: Mounted] = [:]

    /// How far each scroller is moved sideways, for the pages to come.
    private(set) var pans: [Int: CGFloat] = [:]
    private var notes: [Int: String] = [:]
    private var notesEnd: Task<Void, Never>?

    /// When the page of each stretch has died lately.
    private var deaths: [Int: [ContinuousClock.Instant]] = [:]
    /// The text of the part, after its pages have died too often and until one has
    /// painted again.
    private var plain: NSTextField?
    /// What the pages died of. Only something else is worth a try.
    private var deadly: MarkdownPart?
    private var retrying: Task<Void, Never>?
    /// Every word of an answer is new content, and every try may cost a process.
    var retryAfter: Duration = .seconds(10)
    /// The pool should look again whether this view wants pages.
    var onRetry: (() -> Void)?
    var wantsPages: Bool { deadly == nil }

    override public var isFlipped: Bool { true }

    // MARK: Content

    /// Also for every change while the answer is written. Another part takes
    /// another view: this one keeps what the reader has just unfolded.
    public func show(_ part: MarkdownPart, state: PartState) {
        guard part != self.part || state != self.state else { return }
        self.part = part
        self.state = state
        sendToAll()
        if let plain, plain.stringValue != part.text {
            plain.stringValue = part.text
            reportPlainHeight()
        }
        retryIfNew()
    }

    /// Whether all of the part that lies in `rect` has been painted.
    public func isPainted(in rect: NSRect) -> Bool {
        let rect = rect.intersection(bounds)
        guard !rect.isEmpty, plain == nil else { return true }
        var reached = rect.minY
        for (index, item) in mounted.sorted(by: { $0.key < $1.key }) where item.isPainted {
            if CGFloat(index) * Self.stretch <= reached + 0.5 { reached = max(reached, item.reach) }
        }
        return reached >= rect.maxY - 0.5
    }

    /// Where a footnote of this part is, if a page shows the part.
    public func rect(ofFootnote label: String) async -> CGRect? {
        guard let item = mounted.values.first else { return nil }
        return await item.page.rect(ofFootnote: label)
    }

    /// See `MarkdownPage.select`. A page has the words of the whole part.
    public func select(_ words: String, backwards: Bool, caseSensitive: Bool, anew: Bool) async -> CGRect? {
        guard let item = mounted.min(by: { $0.key < $1.key })?.value else { return nil }
        return await item.page.select(words, backwards: backwards, caseSensitive: caseSensitive, anew: anew)
    }

    // MARK: Pages

    /// The stretches of a part of this height, from top to bottom. The last one
    /// is between half and one and a half as long as the others, so that a part
    /// of 4,000 points, as many are, needs one page.
    nonisolated static func stretches(height: CGFloat) -> [Range<CGFloat>] {
        let count = max(1, Int(((height - stretch / 2) / stretch).rounded(.up)))
        return (0..<count).map { index in
            let start = CGFloat(index) * stretch
            return start..<(index == count - 1 ? max(start, height) : start + stretch)
        }
    }

    func page(at index: Int) -> MarkdownPage? { mounted[index]?.page }
    var mountedStretches: [Int] { Array(mounted.keys) }

    /// Shows a stretch on `page`, unseen until it has painted.
    func mount(_ page: MarkdownPage, stretch index: Int, generation: Int) {
        let item = Mounted(page: page, generation: generation)
        mounted[index] = item
        page.alphaValue = 0
        page.onMessage = { [weak self] in self?.receive($0, from: index) }
        page.onLink = { [weak self] in self?.onAction?(.open($0)) }
        addSubview(page)
        layoutPages()
        send(to: item, stretch: index)
    }

    func unmount(_ index: Int) -> MarkdownPage? {
        guard let item = mounted.removeValue(forKey: index) else { return nil }
        item.page.alphaValue = 0
        item.page.onMessage = nil
        item.page.onLink = nil
        return item.page
    }

    override public func setFrameSize(_ size: NSSize) {
        // A block that grows while it is written: whoever showed its end goes on
        // to, until the page of a new stretch has painted.
        for item in mounted.values where item.reach >= bounds.height {
            item.reach = max(item.reach, size.height)
        }
        let isNewWidth = size.width != bounds.width
        super.setFrameSize(size)
        layoutPages()
        layoutPlain()
        // Later, as a page would: the owner is laying out just now.
        if isNewWidth, plain != nil { Task { [weak self] in self?.reportPlainHeight() } }
    }

    private func offset(of index: Int) -> CGFloat {
        index == 0 ? Self.bleed : -CGFloat(index) * Self.stretch
    }

    private func layoutPages() {
        let stretches = Self.stretches(height: bounds.height)
        for (index, item) in mounted {
            // A part that got shorter: the pool takes the page at its next look.
            guard index < stretches.count else {
                item.page.alphaValue = 0
                continue
            }
            item.page.setStretch(stretches.count > 1)
            let own = stretches[index]
            let isLast = index == stretches.count - 1
            if isLast || mounted[index + 1]?.isPainted == true {
                item.reach = own.upperBound
            } else {
                item.reach = min(max(item.reach, own.upperBound), bounds.height, own.upperBound + Self.stretch)
            }
            let top = index == 0 ? -Self.bleed : own.lowerBound
            let bottom = item.reach + (item.reach >= bounds.height ? Self.bleed : 0)
            let frame = NSRect(x: 0, y: top, width: bounds.width, height: max(1, bottom - top))
            if item.page.frame != frame { item.page.frame = frame }
            if item.isPainted { item.page.alphaValue = 1 }
        }
    }

    private func send(to item: Mounted, stretch index: Int) {
        guard let part else { return }
        item.page.show(.init(
            generation: item.generation,
            part: part,
            state: state,
            offset: offset(of: index),
            isStretch: Self.stretches(height: bounds.height).count > 1,
            pans: pans,
            notes: notes
        ))
    }

    private func sendToAll(but index: Int? = nil) {
        for (other, item) in mounted where other != index { send(to: item, stretch: other) }
    }

    // MARK: Plain text

    var plainText: String? { plain?.stringValue }

    /// Some content may crash WebKit whenever it is shown: three deaths within a
    /// minute are taken for that.
    func pageDied(stretch: Int, at now: ContinuousClock.Instant) {
        let recent = deaths[stretch, default: []].filter { $0.duration(to: now) < .seconds(60) } + [now]
        deaths[stretch] = recent
        guard recent.count >= 3, let part else { return }
        deadly = part
        if plain == nil {
            let label = NSTextField(wrappingLabelWithString: part.text)
            label.font = .preferredFont(forTextStyle: .body)
            label.isSelectable = true
            plain = label
            addSubview(label)
            layoutPlain()
        }
        reportPlainHeight()
    }

    private func retryIfNew() {
        guard let deadly, part != deadly, retrying == nil else { return }
        retrying = Task { [weak self, retryAfter] in
            try? await Task.sleep(for: retryAfter)
            guard let self else { return }
            self.retrying = nil
            guard self.part != self.deadly else { return }
            self.deadly = nil
            self.onRetry?()
        }
    }

    private func layoutPlain() {
        guard let plain else { return }
        let width = min(bounds.width - 2 * Self.margin, 720)
        plain.frame = NSRect(x: (bounds.width - width) / 2, y: 0, width: width, height: bounds.height)
        plain.preferredMaxLayoutWidth = width
    }

    private func reportPlainHeight() {
        // A page that tries tells the height itself.
        guard let plain, !wantsPages else { return }
        let size = NSSize(width: plain.frame.width, height: .greatestFiniteMagnitude)
        let height = plain.sizeThatFits(size).height.rounded(.up)
        if height != bounds.height { onHeight?(height) }
    }

    // MARK: Messages

    private func receive(_ message: PageMessage, from index: Int) {
        guard let part, let item = mounted[index], message.generation == item.generation else { return }
        switch message {
        case .ready:
            break
        case .height(_, let height):
            if abs(height - bounds.height) > 0.01 { onHeight?(height) }
        case .painted:
            item.isPainted = true
            plain?.removeFromSuperview()
            plain = nil
            layoutPages()
        case .details(_, let number, let isOpen):
            state.details[number] = isOpen
            sendToAll(but: index)
            onAction?(.details(number, isOpen: isOpen))
        case .code(_, .dismiss, let number, _):
            onAction?(.dismissOutput(number))
        case .code(_, let button, let number, let shown):
            press(button, number: number, shown: shown, in: part, on: item.page)
        case .link(_, let use, let href, let text):
            guard let link = MarkdownSource.link(to: href, text: text, in: part.html) else { return }
            switch use {
            case .follow:
                if link.href.hasPrefix("#") { onAction?(.footnote(String(link.href.dropFirst()))) }
            case .send:
                guard let url = URL(string: link.href), ["http", "https"].contains(url.scheme?.lowercased()) else { return }
                onAction?(.sendToRemarkable(url: url, title: link.text))
            }
        case .pan(_, let scroller, let left):
            pans[scroller] = left
            for (other, item) in mounted where other != index { item.page.pan(scroller, to: left) }
        }
    }

    /// What is copied or run has to be what the reader saw when they clicked. It
    /// may be another by now, as the answer is still being written.
    private func press(
        _ button: PageMessage.CodeButton, number: Int, shown: String, in part: MarkdownPart, on page: MarkdownPage
    ) {
        guard let block = MarkdownSource.codeBlock(number, in: part.html),
              MarkdownSource.isShown(block.source, as: shown)
        else {
            let what = switch button {
            case .copy: "Not copied"
            case .run: "Not run"
            case .ask, .dismiss: "Not asked"
            }
            note("\(what). The code has changed since your click, or it cannot be read exactly as it is shown.", at: number)
            return
        }
        note(nil, at: number)
        switch button {
        case .copy:
            page.confirmCopy(number)
            onAction?(.copy(block))
        case .run:
            if MarkdownSource.isRunnable(number, in: part.html) { onAction?(.run(block)) }
        case .ask:
            if case .finished = state.runs[number] { onAction?(.askAboutOutput(block)) }
        case .dismiss:
            break
        }
    }

    /// Every page of the part shows it, as it has a height.
    private func note(_ text: String?, at number: Int) {
        guard notes[number] != text else { return }
        notes[number] = text
        sendToAll()
        notesEnd?.cancel()
        guard !notes.isEmpty else { return }
        notesEnd = Task { [weak self] in
            try? await Task.sleep(for: .seconds(8))
            guard let self, !Task.isCancelled else { return }
            self.notes = [:]
            self.sendToAll()
        }
    }
}
