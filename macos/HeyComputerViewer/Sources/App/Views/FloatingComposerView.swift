import AppKit
import Darwin
import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerLook
import UniformTypeIdentifiers
import ViewerShared
import ViewerVoice

// MARK: - Private 0600 Temp Image Helper

private enum ComposerPasteFileHelper {
    static func writePrivateTempPNG(_ pngData: Data, prefix: String = "hey-computer-paste") -> ComposerAttachment? {
        let dirURL = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        let filename = "\(prefix)-\(UUID().uuidString.lowercased()).png"
        let fileURL = dirURL.appendingPathComponent(filename, isDirectory: false)
        let path = fileURL.path

        let fd = Darwin.open(path, O_CREAT | O_EXCL | O_WRONLY, 0o600)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }

        let wroteAll: Bool = pngData.withUnsafeBytes { rawBuffer in
            guard let base = rawBuffer.baseAddress else { return false }
            var sent = 0
            let total = rawBuffer.count
            while sent < total {
                let n = Darwin.write(fd, base.advanced(by: sent), total - sent)
                if n > 0 {
                    sent += n
                } else if n < 0 && errno == EINTR {
                    continue
                } else {
                    return false
                }
            }
            return true
        }

        guard wroteAll else {
            Darwin.unlink(path)
            return nil
        }

        return ComposerAttachment(
            path: path,
            displayName: filename,
            mimeType: "image/png",
            byteSize: Int64(pngData.count)
        )
    }

    static func pngData(from image: NSImage) -> Data? {
        guard let tiff = image.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff)
        else {
            return nil
        }
        return rep.representation(using: .png, properties: [:])
    }
}

// MARK: - Auto-Growing Multiline NSTextView

final class ComposerNSTextView: NSTextView {
    var onSend: (() -> Void)?
    var onNudge: (() -> Void)?
    var onAttachItems: (([ComposerAttachment]) -> Void)?
    var onHeightChange: ((CGFloat) -> Void)?
    /// In the coordinates of the window.
    var onCaret: ((CGPoint) -> Void)?

    override func keyDown(with event: NSEvent) {
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)

        // Escape (keyCode 53, no IME marked text) -> exit composer back to Normal mode.
        if event.keyCode == 53 && flags.isEmpty && !hasMarkedText() {
            window?.makeFirstResponder(nil)
            return
        }

        // Ctrl+w -> delete word backward (matching Linux viewer).
        if flags == [.control], event.charactersIgnoringModifiers?.lowercased() == "w" {
            deleteWordBackward(nil)
            notifyHeight()
            return
        }

        // Return (keyCode 36) or Numpad Enter (keyCode 76)
        if (event.keyCode == 36 || event.keyCode == 76) && !hasMarkedText() {
            if flags.contains(.shift) {
                super.insertNewline(nil)
                notifyHeight()
                return
            }
            if flags.contains(.option) {
                onNudge?()
                return
            }
            if flags.isDisjoint(with: [.command, .control]) {
                onSend?()
                return
            }
        }
        super.keyDown(with: event)
    }

    override func paste(_ sender: Any?) {
        let pb = NSPasteboard.general

        // 1. Pasted Finder file URLs -> attach files directly.
        if let fileURLs = pb.readObjects(
            forClasses: [NSURL.self],
            options: [.urlReadingFileURLsOnly: true]
        ) as? [URL], !fileURLs.isEmpty {
            let items = fileURLs.compactMap { ComposerAttachment(fileURL: $0) }
            if !items.isEmpty {
                onAttachItems?(items)
                return
            }
        }

        // 2. Plain text -> paste cleanly without rich formatting.
        if let text = pb.string(forType: .string), !text.isEmpty {
            super.pasteAsPlainText(sender)
            notifyHeight()
            return
        }

        // 3. Clipboard image (screenshot / copied image) -> save 0600 temp PNG & attach.
        if let pngBytes = pb.data(forType: .png), !pngBytes.isEmpty {
            if let attachment = ComposerPasteFileHelper.writePrivateTempPNG(pngBytes) {
                onAttachItems?([attachment])
                return
            }
        }
        if let tiffBytes = pb.data(forType: .tiff),
           let rep = NSBitmapImageRep(data: tiffBytes),
           let pngBytes = rep.representation(using: .png, properties: [:]),
           let attachment = ComposerPasteFileHelper.writePrivateTempPNG(pngBytes)
        {
            onAttachItems?([attachment])
            return
        }
        if let image = NSImage(pasteboard: pb),
           let pngBytes = ComposerPasteFileHelper.pngData(from: image),
           let attachment = ComposerPasteFileHelper.writePrivateTempPNG(pngBytes)
        {
            onAttachItems?([attachment])
            return
        }

        super.pasteAsPlainText(sender)
        notifyHeight()
    }

    /// One line is as large as the box has room for, more of them are smaller, as on Android.
    static let lineFont = NSFont.systemFont(ofSize: 17)
    private static let wrappedFont = NSFont.systemFont(ofSize: 15)

    /// Asked for the large line only, whatever the size is now: else it could go to and fro between both.
    private var wraps: Bool {
        guard let textContainer, textContainer.size.width > 0 else { return false }
        return Self.wraps(string, in: textContainer.size.width - 2 * textContainer.lineFragmentPadding)
    }

    private static func wraps(_ text: String, in room: CGFloat) -> Bool {
        text.contains(where: \.isNewline) || text.utf16.count > 500
            || (text as NSString).size(withAttributes: [.font: lineFont]).width > room
    }

    /// The same for words that are not in the field yet.
    static func font(for text: String, in room: CGFloat) -> NSFont { wraps(text, in: room) ? wrappedFont : lineFont }

    override func setSelectedRanges(_ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        guard let window, let onCaret else { return }
        let caret = window.convertFromScreen(firstRect(forCharacterRange: selectedRange(), actualRange: nil))
        onCaret(CGPoint(x: caret.minX, y: caret.midY))
    }

    override func setFrameSize(_ newSize: NSSize) {
        let widthChanges = newSize.width != frame.width
        super.setFrameSize(newSize)
        if widthChanges { notifyHeight() }
    }

    func notifyHeight() {
        let fitting = wraps ? Self.wrappedFont : Self.lineFont
        // Not while a character is being composed, which has a look of its own.
        if font != fitting, !hasMarkedText() { font = fitting }
        guard let layoutManager = layoutManager, let textContainer = textContainer else { return }
        layoutManager.ensureLayout(for: textContainer)
        let used = layoutManager.usedRect(for: textContainer)
        let lineHeight = font?.boundingRectForFont.height ?? 18
        let computed = max(lineHeight + 6, used.height + textContainerInset.height * 2 + 4)
        onHeightChange?(computed)
    }
}

private struct ComposerTextView: NSViewRepresentable {
    @Binding var text: String
    @Binding var measuredHeight: CGFloat
    let focusTrigger: Int
    /// That can be seen on the glass.
    let accent: Color
    let onSend: () -> Void
    let onNudge: () -> Void
    let onAttachItems: ([ComposerAttachment]) -> Void
    let onCaret: (CGPoint) -> Void
    let onEdit: () -> Void

    private static let minHeight: CGFloat = 26
    private static let maxHeight: CGFloat = 160

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = false
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder
        scrollView.drawsBackground = false
        scrollView.backgroundColor = .clear

        let textView = ComposerNSTextView()
        textView.delegate = context.coordinator
        textView.drawsBackground = false
        textView.backgroundColor = .clear
        textView.isRichText = false
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticDataDetectionEnabled = false
        textView.allowsUndo = true
        textView.font = ComposerNSTextView.lineFont
        textView.textColor = .labelColor
        textView.textContainerInset = NSSize(width: 0, height: 3)
        textView.textContainer?.lineFragmentPadding = 2
        textView.textContainer?.widthTracksTextView = true
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = [.width]
        textView.string = text

        context.coordinator.bind(textView: textView)
        scrollView.documentView = textView

        DispatchQueue.main.async {
            textView.notifyHeight()
        }
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let textView = scrollView.documentView as? ComposerNSTextView else { return }

        textView.onSend = onSend
        textView.onNudge = onNudge
        textView.onAttachItems = onAttachItems
        textView.onCaret = onCaret
        textView.textColor = .labelColor
        // SwiftUI gives these to its own fields.
        textView.insertionPointColor = NSColor(accent)
        textView.selectedTextAttributes = [.backgroundColor: NSColor(accent).withAlphaComponent(0.3)]

        if textView.string != text {
            textView.string = text
            // Its steps are about a text that is gone.
            context.coordinator.undoManager.removeAllActions()
            textView.notifyHeight()
        }

        if context.coordinator.lastFocusTrigger != focusTrigger {
            context.coordinator.lastFocusTrigger = focusTrigger
            DispatchQueue.main.async { [weak textView] in
                guard let textView, let window = textView.window else { return }
                window.makeFirstResponder(textView)
            }
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: ComposerTextView
        var lastFocusTrigger: Int
        /// Not that of the window, which its other text fields share.
        let undoManager = UndoManager()

        func undoManager(for view: NSTextView) -> UndoManager? { undoManager }

        init(_ parent: ComposerTextView) {
            self.parent = parent
            self.lastFocusTrigger = parent.focusTrigger
        }

        func bind(textView: ComposerNSTextView) {
            textView.onSend = parent.onSend
            textView.onNudge = parent.onNudge
            textView.onAttachItems = parent.onAttachItems
            textView.onHeightChange = { [weak self] rawHeight in
                guard let self else { return }
                let clamped = min(max(rawHeight, ComposerTextView.minHeight), ComposerTextView.maxHeight)
                if abs(self.parent.measuredHeight - clamped) > 0.5 {
                    DispatchQueue.main.async {
                        self.parent.measuredHeight = clamped
                    }
                }
            }
        }

        func textDidChange(_ notification: Notification) {
            guard let textView = notification.object as? ComposerNSTextView else { return }
            let latest = textView.string
            if parent.text != latest {
                parent.text = latest
                parent.onEdit()
            }
            textView.notifyHeight()
        }
    }
}

/// The one button of the composer.
enum ComposerAction: Equatable {
    case send, queue, stop, answer, dictate, stopDictating

    var symbol: String {
        switch self {
        case .send, .answer: "arrow.up"
        case .queue: "clock"
        case .stop, .stopDictating: "stop.fill"
        case .dictate: "microphone.fill"
        }
    }

    func name(_ copy: SharedCopy) -> String {
        switch self {
        case .send: copy.composer.send
        case .queue: copy.composer.queue
        case .stop: copy.composer.stop
        case .answer: copy.turn.sendAnswer
        case .dictate: copy.composer.dictate
        case .stopDictating: copy.composer.stopDictating
        }
    }

    /// With the keys that do the same, and for a message that is to wait the one that does not let it.
    func help(_ copy: SharedCopy) -> String {
        switch self {
        case .send, .answer: "\(name(copy)) (↩)"
        case .queue: "\(name(copy)) (↩)\n\(copy.composer.nudge) (⌥↩)"
        case .stop, .dictate, .stopDictating: name(copy)
        }
    }
}

/// The plain style of the system dims a button that is off once more, until it cannot be seen on glass.
private struct AsDrawn: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.opacity(configuration.isPressed ? 0.75 : 1)
    }
}

// MARK: - FloatingComposerView

/// What is heard while the key is down, until it is sent. It lies in the place of what is typed.
@MainActor
struct Heard {
    /// Of both parts, `live` may still change.
    var final = "", live = ""
    /// The key is up.
    var isOver = false
    /// It is no voice, but what went wrong.
    var isWord = false

    /// That of the field, without its margins.
    private static let room: CGFloat = 719
    static let lines = 8

    var text: String { HoldState.join(final, live) }
    var font: NSFont { ComposerNSTextView.font(for: text, in: Self.room) }

    var size: CGSize {
        guard !text.isEmpty else { return .zero }
        let all = (text as NSString).boundingRect(
            with: CGSize(width: Self.room, height: .infinity), options: .usesLineFragmentOrigin, attributes: [.font: font]
        ).size
        return CGSize(width: all.width.rounded(.up), height: min(all.height, CGFloat(Self.lines) * NSLayoutManager().defaultLineHeight(for: font)))
    }

    func colored(isDark: Bool) -> Text {
        let ink = isDark ? Color.white : .black
        let final = Text(final).foregroundStyle(ink.opacity(0.87)), live = Text(live).foregroundStyle(ink.opacity(isDark ? 0.6 : 0.52))
        return self.live.isEmpty ? final : self.final.isEmpty ? live : Text("\(final) \(live)")
    }
}

/// The glass of the composer, which comes out of the menu bar as a drop and goes back there.
private struct ComposerGlass: ViewModifier {
    let way: Way
    let border: Color, borderWidth: CGFloat
    let isDark: Bool

    func body(content: Content) -> some View {
        let shape = way.shape
        content
            // The system's glass is a light gray on a dark page, and a dark tint only makes it grayer.
            .background(.black.opacity(isDark ? 0.3 : 0), in: shape)
            .glassEffect(.regular.interactive(), in: shape)
            .overlay { shape.stroke(border, lineWidth: borderWidth).allowsHitTesting(false) }
            .background(alignment: .topLeading) {
                if let root = way.rootShape { Color.clear.glassEffect(.regular, in: root) }
            }
    }
}

/// Keeps to an edge of the glass while that grows.
private struct KeepsToEdge: ViewModifier {
    let way: Way
    let isLeft: Bool

    func body(content: Content) -> some View {
        let (offset, scale) = way.place(atLeft: isLeft)
        content.scaleEffect(scale, anchor: isLeft ? .leading : .trailing).offset(offset).opacity(scale > 0 ? 1 : 0)
    }
}

private struct WordsOnTheirWay: ViewModifier {
    let way: Way
    let font: Double

    func body(content: Content) -> some View {
        let way = way.snapshot, font = font
        content.clipShape(Line(width: way.roomForWords(font: font))).visualEffect { view, space in
            let (offset, scale) = way.placeOfWords(space.frame(in: .named(FloatingComposerView.space)), font: font)
            return view.scaleEffect(scale, anchor: .topLeading).offset(offset)
        }
    }

    private struct Line: Shape {
        let width: Double?

        func path(in rect: CGRect) -> Path {
            var rect = rect.insetBy(dx: 0, dy: -4)
            if let width { rect.size.width = width }
            return Path(rect)
        }
    }
}

/// What the face and the wave know of the conversation.
private struct ComposerMoment: Equatable {
    var page = 0
    var isHeard = false, isVain = false, isAsked = false, isWorking = false, isAnswering = false, hasText = false

    func state(_ ended: WaveBar.State) -> WaveBar.State {
        isVain ? .stopped : isHeard ? .listening : isAsked ? .question : isWorking ? isAnswering ? .answering : .thinking : hasText ? .typing : ended
    }

    /// How the last turn ended, until something else is done. What was over before the page came is no news.
    func ended(_ ended: WaveBar.State, after old: Self, hasStopped: Bool) -> WaveBar.State {
        if page != old.page || isWorking || hasText { return .rest }
        return old.isWorking && !isAsked ? hasStopped ? .stopped : .answer : ended
    }
}

struct FloatingComposerView: View {
    @Bindable var appState: AppState
    /// Of the face that sits on it, which the owner puts behind everything else.
    let stage: ComposerStage
    /// Words that come in, in the place of what is typed.
    var heard: Heard?
    let onHeightChanged: (ComposerHeight) -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var editorHeight: CGFloat = 28
    @State private var isDropTargeted: Bool = false
    /// What is left of a turn that has ended here.
    @State private var ended = WaveBar.State.rest

    private static let spacing: CGFloat = 8
    nonisolated static let space = "composer"

    private var isDark: Bool {
        colorScheme == .dark
    }

    private var accentColor: Color {
        appState.themeManager.accent
    }

    private var hasText: Bool { !appState.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// What the one button does now.
    private var action: ComposerAction {
        if isDictating { return .stopDictating }
        if let heard { return heard.isOver ? .send : .dictate }
        if appState.canListen { return .dictate }
        // To stop is in the menu then. A question is answered by voice as well.
        if appState.isAwaitingAnswer, appState.attachments.isEmpty { return hasText ? .answer : .send }
        guard appState.isStreaming else { return .send }
        return appState.hasSomethingToSend ? .queue : .stop
    }

    private var isDictating: Bool { appState.voice?.isDictating(into: appState) == true }

    private var canAct: Bool { heard == nil && [.stop, .dictate, .stopDictating].contains(action) || !appState.isCardStarting && appState.hasSomethingToSend && heard == nil }

    private var placeholderText: String {
        if isDictating { return appState.copy.composer.listening }
        if let heard { return heard.isOver ? appState.copy.composer.writingDown : appState.copy.composer.listening }
        if appState.isAwaitingAnswer { return appState.copy.turn.answerHint }
        if appState.isStreaming { return appState.copy.ask.queuePlaceholder }
        return appState.askContext?.placeholder ?? appState.copy.ask.placeholder
    }

    private var moment: ComposerMoment {
        ComposerMoment(
            page: appState.page.number, isHeard: isDictating || heard?.isOver == false,
            isVain: heard?.isWord == true, isAsked: appState.isAwaitingAnswer,
            isWorking: appState.isWorking, isAnswering: appState.isAnswering, hasText: !appState.composerText.isEmpty || heard?.isOver == true
        )
    }

    var body: some View {
        // So near the drop melts into what it hangs on to.
        GlassEffectContainer(spacing: stage.way.part < 1 ? 30 : 12) {
            VStack(alignment: .leading, spacing: Self.spacing) {
                // Optional hint banner (e.g. from Day Plan widget "Iterate in Chat")
                if let hint = appState.composerHint, !hint.isEmpty {
                    HStack(spacing: 8) {
                        Image(systemName: "sparkles")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(.accentText)
                        Text(hint)
                            .font(.system(size: 12, weight: .medium))
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                        Spacer(minLength: 4)
                        Button {
                            appState.composerHint = nil
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 10, weight: .semibold))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(accentColor.opacity(isDark ? 0.14 : 0.09))
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }

                // Attachment chip strip
                if !appState.attachments.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            ForEach(appState.attachments) { item in
                                attachmentChip(item)
                            }
                        }
                        .padding(.vertical, 2)
                    }
                }

                let changes = appState.cardChanges
                if !changes.isEmpty {
                    CardChangesChip(lines: changes, copy: appState.copy.card) { appState.leaveCardChanges() }
                        .anchorPreference(key: CardChangesBounds.self, value: .bounds) { $0 }
                }

                // Multiline editor with placeholder
                ZStack(alignment: .topLeading) {
                    if heard.map(\.text.isEmpty) ?? appState.composerText.isEmpty {
                        Text(placeholderText)
                            .font(Font(ComposerNSTextView.lineFont))
                            .foregroundStyle(.quiet)
                            .padding(.leading, 3)
                            .padding(.top, 4)
                            .allowsHitTesting(false)
                            .modifier(KeepsToEdge(way: stage.way, isLeft: true))
                    }

                    ComposerTextView(
                        text: $appState.composerText,
                        measuredHeight: $editorHeight,
                        focusTrigger: appState.composerFocusTrigger,
                        accent: AccentText.color(of: accentColor, isDark: isDark),
                        onSend: { Task { await appState.submit() } },
                        onNudge: { Task { await appState.submit(nudge: appState.isStreaming) } },
                        onAttachItems: { newItems in
                            appendAttachments(newItems)
                        },
                        onCaret: { stage.look(atCaret: $0) },
                        onEdit: { appState.voice?.cancelDictation(into: appState) }
                    )
                    .frame(height: heard == nil ? editorHeight : 28)
                    .opacity(heard == nil ? 1 : 0)
                    .modifier(KeepsToEdge(way: stage.way, isLeft: true))

                    if let heard, !heard.text.isEmpty {
                        heard.colored(isDark: isDark)
                            .font(Font(heard.font))
                            .lineLimit(Heard.lines)
                            .truncationMode(.head)
                            .fixedSize(horizontal: false, vertical: true)
                            .modifier(WordsOnTheirWay(way: stage.way, font: heard.font.pointSize))
                            .padding(.leading, 2)
                            .padding(.vertical, 3)
                            .allowsHitTesting(false)
                    }
                }

                // Compact bottom controls row
                HStack(spacing: 8) {
                    Button {
                        openAttachmentPanel()
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.secondary)
                            .frame(width: 26, height: 26)
                            .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                            .clipShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .help(appState.copy.composer.attach)
                    .accessibilityLabel(appState.copy.composer.attach)
                    .modifier(KeepsToEdge(way: stage.way, isLeft: true))

                    Spacer(minLength: 8)

                    button.modifier(KeepsToEdge(way: stage.way, isLeft: false))
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 12)
            .padding(.bottom, 10)
            .frame(maxWidth: ConversationView.maxComposerWidth)
            .coordinateSpace(.named(Self.space))
            .modifier(ComposerGlass(
                way: stage.way, border: isDropTargeted ? accentColor : FlexokiPalette.subtleBorder(isDark: isDark),
                borderWidth: isDropTargeted ? 2 : 1, isDark: isDark
            ))
            .shadow(
                color: .black.opacity(isDark ? 0.34 : 0.10),
                radius: 20,
                y: 8
            )
        }
        .onDrop(of: [.fileURL, .image], isTargeted: $isDropTargeted) { providers in
            handleDrop(providers: providers)
        }
        .backgroundPreferenceValue(CardChangesBounds.self) { chip in
            GeometryReader { proxy in
                let height = ComposerHeight(
                    whole: proxy.size.height, changes: chip.map { proxy[$0].height + Self.spacing } ?? 0
                )
                Color.clear.onChange(of: height, initial: true) { onHeightChanged(height) }
            }
        }
        .background { ComposerWave(stage).padding(1) }
        .overlay { ComposerFront(stage).allowsHitTesting(false) }
        .givesWay(to: stage)
        .onChange(of: moment, initial: true) { old, now in
            ended = now.ended(ended, after: old, hasStopped: appState.conversation.hasStopped)
            stage.show(now.state(ended))
        }
        .onChange(of: heard.map { Way.inDrop($0.size, font: $0.font.pointSize) } ?? .zero) { stage.hold($1) }
        .onChange(of: appState.stepCount) { stage.step() }
        .onAppear { stage.level = { appState.voice?.level(into: appState) ?? 0 } }
    }

    // MARK: - Subviews

    private var button: some View {
        let isStop = action == .stop || action == .stopDictating
        let isFilled = canAct && !isStop
        return Button {
            if action == .dictate || action == .stopDictating {
                appState.voice?.toggleDictation(into: appState)
                return
            }
            Task {
                if action == .stop { await appState.cancelActiveStream() } else { await appState.submit() }
            }
        } label: {
            Group {
                if action == .answer {
                    Text(action.name(appState.copy)).font(.system(size: 13, weight: .semibold)).padding(.horizontal, 13)
                } else {
                    Image(systemName: action.symbol).font(.system(size: isStop ? 11 : 13, weight: .bold)).frame(width: 28)
                }
            }
            .frame(height: 28)
            .foregroundStyle(!canAct ? AnyShapeStyle(.quiet) : isStop ? AnyShapeStyle(.primary) : AnyShapeStyle(.white))
            .background {
                if isFilled {
                    Capsule().fill(.tint).prominentTint()
                } else {
                    Capsule().fill(.primary.opacity(canAct ? 0.16 : 0.1))
                }
            }
            // It takes the gray ones away from a light page.
            .glassEffect(isFilled ? .clear.interactive() : .identity, in: .capsule)
            .contentTransition(.symbolEffect(.replace))
        }
        .buttonStyle(AsDrawn())
        .disabled(!canAct)
        .animation(.smooth(duration: 0.18), value: action)
        .help(action.help(appState.copy))
        .accessibilityLabel(action.name(appState.copy))
    }

    @ViewBuilder
    private func attachmentChip(_ item: ComposerAttachment) -> some View {
        HStack(spacing: 6) {
            Image(systemName: iconForAttachment(item))
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.accentText)

            Text(item.displayName)
                .font(.system(size: 11.5, weight: .medium))
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: 160, alignment: .leading)

            if let bytes = item.byteSize, bytes > 0 {
                Text(ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file))
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundStyle(.secondary)
            }

            Button {
                appState.attachments.removeAll { $0.id == item.id }
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 9.5, weight: .bold))
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .help(appState.copy.composer.removeAttachment)
            .accessibilityLabel(appState.copy.composer.removeAttachment)
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 4)
        .background(Color.primary.opacity(isDark ? 0.10 : 0.06))
        .clipShape(Capsule())
    }

    // MARK: - Helpers

    private func iconForAttachment(_ item: ComposerAttachment) -> String {
        if let mime = item.mimeType?.lowercased(), mime.hasPrefix("image/") {
            return "photo"
        }
        let ext = URL(fileURLWithPath: item.path).pathExtension.lowercased()
        if ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp", "heic"].contains(ext) {
            return "photo"
        }
        if ["md", "txt", "swift", "rs", "ts", "js", "py", "json", "toml", "yaml", "yml"].contains(ext) {
            return "doc.text"
        }
        return "paperclip"
    }

    private func appendAttachments(_ items: [ComposerAttachment]) {
        for item in items {
            if !appState.attachments.contains(where: { $0.path == item.path }) {
                appState.attachments.append(item)
            }
        }
    }

    private func openAttachmentPanel() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.title = appState.copy.composer.attach

        if panel.runModal() == .OK {
            let picked = panel.urls.compactMap { ComposerAttachment(fileURL: $0) }
            appendAttachments(picked)
        }
    }

    private func handleDrop(providers: [NSItemProvider]) -> Bool {
        var accepted = false
        for provider in providers {
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                accepted = true
                provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                    let resolvedURL: URL?
                    if let data = item as? Data {
                        resolvedURL = URL(dataRepresentation: data, relativeTo: nil)
                    } else if let url = item as? URL {
                        resolvedURL = url
                    } else {
                        resolvedURL = nil
                    }
                    guard let fileURL = resolvedURL, fileURL.isFileURL else { return }
                    Task { @MainActor in
                        if let attachment = ComposerAttachment(fileURL: fileURL) {
                            appendAttachments([attachment])
                        }
                    }
                }
            } else if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
                accepted = true
                provider.loadDataRepresentation(forTypeIdentifier: UTType.image.identifier) { data, _ in
                    guard let data, !data.isEmpty else { return }
                    let pngBytes: Data?
                    if let image = NSImage(data: data) {
                        pngBytes = ComposerPasteFileHelper.pngData(from: image) ?? data
                    } else {
                        pngBytes = data
                    }
                    guard let finalBytes = pngBytes else { return }
                    Task { @MainActor in
                        if let attachment = ComposerPasteFileHelper.writePrivateTempPNG(finalBytes, prefix: "hey-computer-drop") {
                            appendAttachments([attachment])
                        }
                    }
                }
            }
        }
        return accepted
    }
}
