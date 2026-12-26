import AppKit
import Darwin
import SwiftUI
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

    static func attachment(fromFileURL url: URL) -> ComposerAttachment? {
        guard url.isFileURL else { return nil }
        let path = url.standardizedFileURL.path
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: path, isDirectory: &isDir), !isDir.boolValue else {
            return nil
        }
        let attrs = try? FileManager.default.attributesOfItem(atPath: path)
        let size = (attrs?[.size] as? NSNumber)?.int64Value
        let ext = url.pathExtension.lowercased()
        let mime = UTType(filenameExtension: ext)?.preferredMIMEType
        return ComposerAttachment(
            path: path,
            displayName: url.lastPathComponent,
            mimeType: mime,
            byteSize: size
        )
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
            let items = fileURLs.compactMap { ComposerPasteFileHelper.attachment(fromFileURL: $0) }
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

    func notifyHeight() {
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
    let isDark: Bool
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
        textView.font = NSFont.systemFont(ofSize: 14, weight: .regular)
        textView.textColor = .labelColor
        textView.insertionPointColor = .labelColor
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
        textView.insertionPointColor = .labelColor

        if textView.string != text {
            textView.string = text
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
    let onHeightChanged: (CGFloat) -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var editorHeight: CGFloat = 28
    @State private var isDropTargeted: Bool = false

    public init(
        appState: AppState,
        onHeightChanged: @escaping (CGFloat) -> Void
    ) {
        self.appState = appState
        self.onHeightChanged = onHeightChanged
    }

    private var isDark: Bool {
        colorScheme == .dark
    }

    private var accentColor: Color {
        FlexokiPalette.primaryAccent(for: appState.themeManager)
    }

    private var canSubmit: Bool {
        !appState.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !appState.attachments.isEmpty
    }

    private var canQueueOrSteer: Bool {
        !appState.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var profileOptions: [String] {
        var seen = Set<String>()
        var list: [String] = []
        let candidates = ["auto"] + appState.availableProfiles
        for item in candidates {
            let norm = item.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !norm.isEmpty else { continue }
            let key = norm.lowercased()
            if seen.insert(key).inserted {
                list.append(norm)
            }
        }
        return list
    }

    private var activeProjectSlug: String? {
        if let slug = appState.selectedProjectSlug, !slug.isEmpty {
            return slug
        }
        if let slug = appState.activeThread?.projectSlug, !slug.isEmpty {
            return slug
        }
        return nil
    }

    private var placeholderText: String {
        if appState.isStreaming {
            return "Queue follow-up..."
        }
        return "Ask Computer..."
    }

    public var body: some View {
        GlassEffectContainer(spacing: 12) {
            VStack(alignment: .leading, spacing: 8) {
                // Optional hint banner (e.g. from Day Plan widget "Iterate in Chat")
                if let hint = appState.composerHint, !hint.isEmpty {
                    HStack(spacing: 8) {
                        Image(systemName: "sparkles")
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(accentColor)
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

                // Multiline editor with placeholder
                ZStack(alignment: .topLeading) {
                    if appState.composerText.isEmpty {
                        Text(placeholderText)
                            .font(.system(size: 14))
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
                        isDark: isDark,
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

                    // Profile picker pill
                    Menu {
                        ForEach(profileOptions, id: \.self) { profile in
                            Button {
                                appState.selectedProfile = profile
                            } label: {
                                HStack {
                                    Text(profileDisplayName(profile))
                                    if appState.selectedProfile.caseInsensitiveCompare(profile) == .orderedSame {
                                        Image(systemName: "checkmark")
                                    }
                                }
                            }
                        }
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: profileIcon(appState.selectedProfile))
                                .font(.system(size: 11, weight: .medium))
                            Text(profileDisplayName(appState.selectedProfile))
                                .font(.system(size: 12, weight: .medium))
                            Image(systemName: "chevron.up.chevron.down")
                                .font(.system(size: 9, weight: .semibold))
                                .foregroundStyle(.secondary)
                        }
                        .padding(.horizontal, 9)
                        .padding(.vertical, 4)
                        .background(Color.primary.opacity(isDark ? 0.08 : 0.05))
                        .clipShape(Capsule())
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                    .help("Model routing profile")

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
                            .foregroundStyle(accentColor)
                            .padding(.horizontal, 9)
                            .padding(.vertical, 4)
                            .background(accentColor.opacity(isDark ? 0.16 : 0.10))
                            .clipShape(Capsule())
                        }
                        .menuStyle(.borderlessButton)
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
            .frame(maxWidth: 740)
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
        .onGeometryChange(for: CGFloat.self) { proxy in
            proxy.size.height
        } action: { newHeight in
            onHeightChanged(newHeight)
        }
    }

    // MARK: - Subviews

    @ViewBuilder
    private var idleSendButton: some View {
        Button {
            Task { await submitComposer(interrupt: false) }
        } label: {
            Image(systemName: "arrow.up")
                .font(.system(size: 13, weight: .bold))
                .foregroundStyle(canSubmit ? Color.white : Color.secondary)
                .frame(width: 28, height: 28)
                .background(canSubmit ? accentColor : Color.primary.opacity(isDark ? 0.10 : 0.08))
                .clipShape(Circle())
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
                .background(canQueueOrSteer ? accentColor : Color.primary.opacity(isDark ? 0.10 : 0.07))
                .clipShape(Capsule())
            }
            .buttonStyle(.plain)
            .disabled(!canQueueOrSteer)
            .help("Interrupt and steer current turn (⌥↩)")

            Button {
                Task { await appState.cancelActiveStream() }
            } label: {
                Image(systemName: "stop.fill")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(.white)
                    .frame(width: 28, height: 28)
                    .background(FlexokiPalette.semanticRed(isDark: isDark))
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
                .foregroundStyle(accentColor)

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
        let trimmed = appState.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty {
            await appState.sendPrompt(interrupt: interrupt)
            return
        }
        guard !appState.attachments.isEmpty else { return }
        let attachmentPaths = appState.attachments.map(\.path)
        let profile = appState.selectedProfile
        let project = appState.selectedProjectSlug
        let replyTo = appState.activeThread?.latestTurnId ?? appState.selectedTurnId
        let isNew = (appState.activeThread == nil)

        appState.attachments = []
        appState.composerHint = nil

        await appState.sendPromptText(
            "",
            profile: profile,
            projectSlug: project,
            replyTo: isNew ? nil : replyTo,
            interrupt: interrupt,
            newConversation: isNew,
            hidePrompt: false,
            attachments: attachmentPaths
        )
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

    private func profileDisplayName(_ profile: String) -> String {
        switch profile.lowercased() {
        case "auto", "default": return "Auto"
        case "fast": return "Fast"
        case "deep": return "Deep"
        case "carbon": return "Carbon"
        default: return profile.capitalized
        }
    }

    private func profileIcon(_ profile: String) -> String {
        switch profile.lowercased() {
        case "fast": return "bolt"
        case "deep": return "brain.head.profile"
        case "carbon": return "flame"
        default: return "sparkles"
        }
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
            let picked = panel.urls.compactMap { ComposerPasteFileHelper.attachment(fromFileURL: $0) }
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
                        if let attachment = ComposerPasteFileHelper.attachment(fromFileURL: fileURL) {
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
