import AppKit
import Darwin
import SwiftUI
import ViewerCards
import ViewerConversation
import UniformTypeIdentifiers
import ViewerShared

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

private final class ComposerNSTextView: NSTextView {
    var isStreaming: Bool = false
    var onSend: (() -> Void)?
    var onQueue: (() -> Void)?
    var onSteer: (() -> Void)?
    var onAttachItems: (([ComposerAttachment]) -> Void)?
    var onHeightChange: ((CGFloat) -> Void)?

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
                if isStreaming {
                    onSteer?()
                } else {
                    onSend?()
                }
                return
            }
            if flags.isDisjoint(with: [.command, .control]) {
                if isStreaming {
                    onQueue?()
                } else {
                    onSend?()
                }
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
        if string.contains(where: \.isNewline) || string.utf16.count > 500 { return true }
        let width = (string as NSString).size(withAttributes: [.font: Self.lineFont]).width
        return width > textContainer.size.width - 2 * textContainer.lineFragmentPadding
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
    let isStreaming: Bool
    let focusTrigger: Int
    /// That can be seen on the glass.
    let accent: Color
    let onSend: () -> Void
    let onQueue: () -> Void
    let onSteer: () -> Void
    let onAttachItems: ([ComposerAttachment]) -> Void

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

        textView.isStreaming = isStreaming
        textView.onSend = onSend
        textView.onQueue = onQueue
        textView.onSteer = onSteer
        textView.onAttachItems = onAttachItems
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
            textView.isStreaming = parent.isStreaming
            textView.onSend = parent.onSend
            textView.onQueue = parent.onQueue
            textView.onSteer = parent.onSteer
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
            }
            textView.notifyHeight()
        }
    }
}

// MARK: - FloatingComposerView

public struct FloatingComposerView: View {
    @Bindable var appState: AppState
    let onHeightChanged: (ComposerHeight) -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var editorHeight: CGFloat = 28
    @State private var isDropTargeted: Bool = false

    private static let spacing: CGFloat = 8

    init(
        appState: AppState,
        onHeightChanged: @escaping (ComposerHeight) -> Void
    ) {
        self.appState = appState
        self.onHeightChanged = onHeightChanged
    }

    private var isDark: Bool {
        colorScheme == .dark
    }

    private var accentColor: Color {
        appState.themeManager.accent
    }

    private var canSubmit: Bool {
        !appState.isCardStarting && hasSomethingToSend
    }

    private var hasSomethingToSend: Bool {
        !appState.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !appState.attachments.isEmpty
            || appState.askContext?.defaultPrompt != nil
    }

    private var canQueueOrSteer: Bool {
        !appState.isCardStarting && !appState.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var activeProjectSlug: String? {
        appState.selectedProjectSlug.flatMap { $0.isEmpty ? nil : $0 }
    }

    private var placeholderText: String {
        if appState.isStreaming {
            return appState.copy.ask.queuePlaceholder
        }
        return appState.askContext?.placeholder ?? appState.copy.ask.placeholder
    }

    public var body: some View {
        GlassEffectContainer(spacing: 12) {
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
                    if appState.composerText.isEmpty {
                        Text(placeholderText)
                            .font(Font(ComposerNSTextView.lineFont))
                            .foregroundStyle(.secondary.opacity(0.75))
                            .padding(.leading, 3)
                            .padding(.top, 4)
                            .allowsHitTesting(false)
                    }

                    ComposerTextView(
                        text: $appState.composerText,
                        measuredHeight: $editorHeight,
                        isStreaming: appState.isStreaming,
                        focusTrigger: appState.composerFocusTrigger,
                        accent: AccentText.color(of: accentColor, isDark: isDark),
                        onSend: {
                            Task { await submitComposer(interrupt: false) }
                        },
                        onQueue: {
                            Task { await appState.queuePrompt() }
                        },
                        onSteer: {
                            Task { await submitComposer(interrupt: true) }
                        },
                        onAttachItems: { newItems in
                            appendAttachments(newItems)
                        }
                    )
                    .frame(height: editorHeight)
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
                    .help("Attach files or images")

                    // Project context pill
                    if let slug = activeProjectSlug {
                        Menu {
                            Button("Clear Project Context") {
                                appState.selectedProjectSlug = nil
                            }
                            if !appState.projects.isEmpty {
                                Divider()
                                ForEach(appState.projects) { project in
                                    Button {
                                        appState.selectedProjectSlug = project.summary.slug
                                    } label: {
                                        HStack {
                                            Text(project.summary.title)
                                            if project.summary.slug == slug {
                                                Image(systemName: "checkmark")
                                            }
                                        }
                                    }
                                }
                            }
                        } label: {
                            HStack(spacing: 4) {
                                Image(systemName: "folder")
                                    .font(.system(size: 10.5, weight: .medium))
                                Text(slug)
                                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                    .lineLimit(1)
                            }
                            .foregroundStyle(.accentText)
                            .padding(.horizontal, 9)
                            .padding(.vertical, 4)
                            .background(accentColor.opacity(isDark ? 0.16 : 0.10))
                            .clipShape(Capsule())
                        }
                        .menuStyle(.borderlessButton)
                        // It draws its label itself, and goes by this alone.
                        .tint(AccentText.color(of: accentColor, isDark: isDark))
                        .fixedSize()
                        .help("Project context: \(slug)")
                    }

                    Spacer(minLength: 8)

                    if appState.isStreaming {
                        streamingActionButtons
                    } else {
                        idleSendButton
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 12)
            .padding(.bottom, 10)
            .frame(maxWidth: ConversationView.maxComposerWidth)
            // The system's glass is a light gray on a dark page, and a dark tint only makes it grayer.
            .background(.black.opacity(isDark ? 0.3 : 0), in: .rect(cornerRadius: 24))
            .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 24))
            .overlay(
                RoundedRectangle(cornerRadius: 24, style: .continuous)
                    .stroke(
                        isDropTargeted ? accentColor : FlexokiPalette.subtleBorder(isDark: isDark),
                        lineWidth: isDropTargeted ? 2 : 1
                    )
            )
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
    }

    // MARK: - Subviews

    /// Under white words.
    @ViewBuilder
    private func actionFill(_ isReady: Bool, in shape: some Shape) -> some View {
        if isReady {
            shape.fill(.tint).prominentTint()
        } else {
            shape.fill(Color.primary.opacity(isDark ? 0.10 : 0.08))
        }
    }

    @ViewBuilder
    private var idleSendButton: some View {
        Button {
            Task { await submitComposer(interrupt: false) }
        } label: {
            Image(systemName: "arrow.up")
                .font(.system(size: 13, weight: .bold))
                .foregroundStyle(canSubmit ? Color.white : Color.secondary)
                .frame(width: 28, height: 28)
                .background { actionFill(canSubmit, in: .circle) }
        }
        .buttonStyle(.plain)
        .disabled(!canSubmit)
        .help("Send (↩)")
    }

    @ViewBuilder
    private var streamingActionButtons: some View {
        HStack(spacing: 6) {
            Button {
                Task { await appState.queuePrompt() }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "text.badge.plus")
                        .font(.system(size: 11, weight: .semibold))
                    Text("Queue")
                        .font(.system(size: 12, weight: .medium))
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(Color.primary.opacity(isDark ? 0.12 : 0.08))
                .clipShape(Capsule())
            }
            .buttonStyle(.plain)
            .disabled(!canQueueOrSteer)
            .help("Queue follow-up after current turn (↩)")

            Button {
                Task { await submitComposer(interrupt: true) }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "arrow.triangle.turn.up.right.diamond.fill")
                        .font(.system(size: 10.5, weight: .semibold))
                    Text("Steer")
                        .font(.system(size: 12, weight: .semibold))
                    Text("⌥↩")
                        .font(.system(size: 10, weight: .medium, design: .monospaced))
                        .opacity(0.75)
                }
                .foregroundStyle(canQueueOrSteer ? Color.white : Color.secondary)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background { actionFill(canQueueOrSteer, in: .capsule) }
            }
            .buttonStyle(.plain)
            .disabled(!canQueueOrSteer)
            .help("Interrupt and steer current turn (⌥↩)")

            Button {
                Task { await appState.cancelActiveStream() }
            } label: {
                Image(systemName: "stop.fill")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(.primary)
                    .frame(width: 28, height: 28)
                    .background(Color.primary.opacity(isDark ? 0.16 : 0.10))
                    .clipShape(Circle())
            }
            .buttonStyle(.plain)
            .help("Stop running turn")
        }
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
            .help("Remove attachment")
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 4)
        .background(Color.primary.opacity(isDark ? 0.10 : 0.06))
        .clipShape(Capsule())
    }

    // MARK: - Helpers

    private func submitComposer(interrupt: Bool) async {
        await appState.sendPrompt(interrupt: interrupt)
    }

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
        panel.prompt = "Attach"
        panel.title = "Attach Files or Images"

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
