import AppKit
import SwiftUI
import ViewerCards
import ViewerConversation
import ViewerLook
import ViewerShared

// MARK: - Local Keyboard Shortcut Monitor

@MainActor
private final class ViewerKeyMonitor {
    private var monitor: Any?

    func start(handler: @escaping @MainActor (NSEvent) -> NSEvent?) {
        stop()
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            handler(event)
        }
    }

    func stop() {
        if let monitor {
            NSEvent.removeMonitor(monitor)
            self.monitor = nil
        }
    }
}

/// The window: one conversation or document, or the list of all of them. Its title is above it, and grows into
/// the switcher.
public struct WindowView: View {
    @Bindable var appState: AppState

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var isStill
    @Namespace private var glass
    @State private var keyMonitor = ViewerKeyMonitor()
    @State private var composerHeight = ComposerHeight(whole: 112)
    @State private var lastGKeyTime: Date?

    /// The title and the buttons beside it. What is read begins below, and is gone before it gets there.
    private static let barInset: CGFloat = 8, barHeight: CGFloat = 36, topInset: CGFloat = 88
    /// Beside the buttons of the window.
    private static let titleInset: CGFloat = 96
    private static let composerBottom: CGFloat = 16

    public init(appState: AppState) {
        self.appState = appState
    }

    private var isDark: Bool { colorScheme == .dark }
    private var accentColor: Color { appState.themeManager.accent }

    /// A document has none, and neither has the list: a conversation begins in the prompt.
    private var hasComposer: Bool { appState.hasThread && !appState.showsList }
    private var bottomInset: CGFloat { hasComposer ? composerHeight.whole + Self.composerBottom + WaveBar.room + 8 : 48 }

    private var exportDocumentTitle: String {
        [appState.standaloneMarkdown?.title, appState.activeThread?.title].compactMap(\.self).first { !$0.isEmpty }
            ?? appState.copy.brand.app
    }

    private var lacksKey: Bool { appState.voice?.lacksKey == true }
    private var noteHeight: CGFloat { lacksKey ? 40 : 0 }

    public var body: some View {
        content
        .sheet(item: $appState.snippetConfirmRequest) { request in
            SnippetConfirmSheet(
                request: request,
                copy: appState.copy,
                accentColor: accentColor,
                onConfirm: {
                    Task { await appState.confirmSnippetRun() }
                },
                onCancel: {
                    appState.cancelSnippetConfirm()
                }
            )
        }
        .sheet(isPresented: $appState.shortcutsSheetVisible) {
            ShortcutsSheetView(copy: appState.copy) {
                appState.shortcutsSheetVisible = false
            }
        }
        .sheet(isPresented: $appState.exportSheetVisible) {
            ExportSheetView(
                title: exportDocumentTitle,
                copy: appState.copy,
                onSelectFormat: { format in
                    appState.exportSheetVisible = false
                    Task { await performExport(format: format) }
                },
                onClose: {
                    appState.exportSheetVisible = false
                }
            )
        }
        .onAppear {
            appState.themeManager.syncSystemColorScheme(colorScheme)
            installKeyMonitor()
        }
        .onDisappear {
            keyMonitor.stop()
        }
        .onChange(of: colorScheme) { _, nextScheme in
            appState.themeManager.syncSystemColorScheme(nextScheme)
        }
        .onChange(of: appState.switcherVisible) { _, isOpen in
            guard isOpen else { return }
            // The arrows and Return are for its list now.
            appState.conversation.view.releaseCard()
            appState.switcher.reset()
            appState.switcher.focus()
            Task { await appState.loadHistory(quietly: true) }
        }
        .onChange(of: appState.showsList) { _, isShown in
            if isShown, appState.findVisible { closeFindBar() }
        }
        // Around the sheets too.
        .themeColor(accentColor)
    }

    private var content: some View {
        GeometryReader { space in
            ZStack(alignment: .top) {
                WindowGlass(isDark: isDark)

                // Stays while the list is shown.
                ConversationHost(
                    model: appState.conversation, topInset: Self.topInset + noteHeight, bottomInset: bottomInset,
                    changesHeight: composerHeight.changes
                )
                    .opacity(appState.showsList ? 0 : 1)
                    .allowsHitTesting(!appState.showsList)
                    .accessibilityHidden(appState.showsList)

                if appState.showsList { ConversationListPage(appState: appState, topInset: Self.topInset - 24 + noteHeight) }
                if hasComposer { composer }
                bar
                notices
                switcher(in: space.size)
            }
            .animation(.smooth(duration: 0.18), value: appState.showsList)
            .animation(isStill ? .smooth(duration: 0.15) : .spring(response: 0.32, dampingFraction: 0.8), value: appState.switcherVisible)
            .animation(.spring(response: 0.28, dampingFraction: 0.88), value: appState.findVisible)
            .animation(.spring(response: 0.28, dampingFraction: 0.88), value: appState.toasts.count)
        }
        // The title bar is a part of the page.
        .ignoresSafeArea()
    }

    private var composer: some View {
        WindowComposer(appState: appState) { measured in
            guard abs(composerHeight.whole - measured.whole) > 1 || composerHeight.changes != measured.changes
            else { return }
            composerHeight = measured
        }
        .padding(.horizontal, 20)
        .padding(.bottom, Self.composerBottom)
        .frame(maxHeight: .infinity, alignment: .bottom)
        // Together with the face, which never fades.
        .transition(isStill ? .opacity : .offset(y: composerHeight.whole + Self.composerBottom + WaveBar.room))
    }

    // MARK: - Title & Switcher

    private var bar: some View {
        HStack(spacing: 8) {
            Spacer()
            moreMenu
        }
        .padding(.horizontal, 12)
        .padding(.top, Self.barInset)
    }

    private func switcher(in space: CGSize) -> some View {
        ZStack(alignment: .top) {
            if appState.switcherVisible {
                // Nothing below is dark for it. A click there puts it away.
                Button { appState.switcherVisible = false } label: { Color.clear.contentShape(.rect) }
                    .buttonStyle(.plain).focusable(false).accessibilityHidden(true)
            }
            GlassEffectContainer {
                if appState.switcherVisible {
                    SwitcherPanel(appState: appState, picker: appState.switcher, maxHeight: switcherHeight(in: space)) {
                        appState.showList()
                    }
                    .modifier(PaperGlass(shape: .rect(cornerRadius: SwitcherPanel.radius), isDark: isDark))
                    .glassEffectID("switcher", in: glass)
                    .padding(.horizontal, 16)
                    .padding(.top, 96)
                    .frame(maxWidth: .infinity)
                } else {
                    title
                        .glassEffectID("switcher", in: glass)
                        .padding(.leading, Self.titleInset)
                        .padding(.top, Self.barInset)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    private func switcherHeight(in space: CGSize) -> CGFloat {
        space.height - 96 - 16 - (hasComposer ? composerHeight.whole + Self.composerBottom : 0)
    }

    private var waiting: Int { appState.historyFeed.activeThreads.count { $0.pendingQuestion != nil } }

    private var title: some View {
        Button { appState.switcherVisible = true } label: {
            HStack(spacing: 8) {
                Image(systemName: "bubble.left").font(.system(size: 14, weight: .medium)).accessibilityHidden(true)
                Text(appState.windowTitle).font(.system(size: 14, weight: .semibold)).lineLimit(1).frame(maxWidth: 320, alignment: .leading)
                    .fixedSize(horizontal: true, vertical: false)
                if waiting > 0 {
                    Text("\(waiting)")
                        .font(.system(size: 12, weight: .bold))
                        .monospacedDigit()
                        .foregroundStyle(NeedsYouColors.colors(colorScheme).signInk)
                        .padding(.horizontal, 6)
                        .frame(minWidth: 20, minHeight: 20)
                        .background(NeedsYouColors.colors(colorScheme).sign, in: .capsule)
                        .accessibilityLabel(appState.copy.list.waiting(waiting))
                }
            }
            .padding(.horizontal, 14)
            .frame(height: Self.barHeight)
            .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: Self.barHeight / 2))
        .help("\(appState.copy.list.all) (⌘K)")
    }

    private var moreMenu: some View {
        Menu {
            if !appState.showsList {
                if appState.isStreaming {
                    Button(appState.copy.composer.stop) { Task { await appState.cancelActiveStream() } }
                    Divider()
                }
                Button(appState.copy.action.find) { openFindBar() }
                if appState.hasThread {
                    Button(appState.copy.turn.copyAnswer) { appState.copyLatestAnswer(plain: false) }
                    Toggle(appState.copy.action.info, isOn: Binding(
                        get: { appState.bootFlags.showTurnInfo }, set: { _ in appState.toggleTurnInfo() }
                    ))
                }
                Button(appState.copy.action.export) { appState.exportSheetVisible = true }
                Divider()
            }
            Button(appState.copy.action.shortcuts) { appState.shortcutsSheetVisible = true }
        } label: {
            Image(systemName: "ellipsis").font(.system(size: 14, weight: .semibold)).frame(width: Self.barHeight, height: Self.barHeight)
                .contentShape(.circle)
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .glassEffect(.regular.interactive(), in: .circle)
        .help(appState.copy.action.more)
        .accessibilityLabel(appState.copy.action.more)
    }

    private var notices: some View {
        ZStack(alignment: .top) {
            toastOverlay.frame(maxWidth: .infinity, alignment: .top)
            if appState.findVisible {
                FloatingFindBar(appState: appState, onClose: closeFindBar)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .padding(.top, Self.barInset + Self.barHeight + 8)
        .padding(.horizontal, 12)
        .allowsHitTesting(appState.findVisible || lacksKey || !appState.toasts.isEmpty)
    }

    /// For who did not want it at the start. Else the key does nothing, and nobody knows why.
    private var keyNote: some View {
        HStack(spacing: 8) {
            Text(appState.copy.voice.keyTitle).foregroundStyle(.quiet)
            Button(appState.copy.voice.openSettings) { VoicePermissions.openSettings(.key) }
                .buttonStyle(.plain)
                .foregroundStyle(.accentText)
        }
        .font(.system(size: 12.5, weight: .medium))
        .lineLimit(1)
        .padding(.horizontal, 14)
        .frame(height: 32)
        // What is read scrolls by below it.
        .modifier(PaperGlass(shape: .capsule, isDark: isDark))
        .help(appState.copy.voice.key)
    }

    // MARK: - Floating Liquid Glass Toast Stack

    private var toastOverlay: some View {
        VStack(spacing: 8) {
            if lacksKey { keyNote }
            ForEach(appState.toasts) { toast in
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        Image(systemName: toastIcon(toast.kind))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(toastStyle(toast.kind))

                        Text(toast.message)
                            .font(.system(size: 12.5, weight: .medium))
                            .lineLimit(2)

                        if let path = toast.path {
                            Button("Reveal in Finder") {
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                            }
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(.accentText)
                            .environment(\.isOnTint, true)
                            .buttonStyle(.plain)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(accentColor.opacity(isDark ? 0.18 : 0.12))
                            .clipShape(Capsule())
                        }

                        Button {
                            appState.dismissToast(toast.id)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 10, weight: .bold))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .modifier(PaperGlass(shape: .capsule, isDark: isDark))
                    .overlay(
                        Capsule()
                            .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                    )
                    .shadow(color: .black.opacity(isDark ? 0.28 : 0.08), radius: 12, y: 4)
                }
                .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
    }

    // MARK: - Global Keyboard Shortcuts (Linux-Parity Vim Normal Mode + macOS Commands)

    private func installKeyMonitor() {
        keyMonitor.start { event in
            handleKeyEvent(event)
        }
    }

    private var isTextInputFocused: Bool {
        guard let responder = NSApp.keyWindow?.firstResponder else { return false }
        return responder is NSTextView || responder is NSText || responder is NSTextField
    }

    private var isFindBarInputFocused: Bool {
        guard appState.findVisible,
              let tv = NSApp.keyWindow?.firstResponder as? NSTextView,
              tv.isFieldEditor,
              let field = tv.delegate as? NSTextField
        else {
            return false
        }
        return field.placeholderString == appState.copy.action.find
    }

    private var anySheetOpen: Bool {
        appState.shortcutsSheetVisible
            || appState.exportSheetVisible
            || appState.snippetConfirmRequest != nil
    }

    private func handleKeyEvent(_ event: NSEvent) -> NSEvent? {
        // Never hijack events from system panels (NSOpenPanel, NSSavePanel, alerts).
        if event.window is NSPanel {
            return event
        }

        // Preserve active IME composition unconditionally.
        if let textView = NSApp.keyWindow?.firstResponder as? NSTextView, textView.hasMarkedText() {
            return event
        }

        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let baseChars = event.charactersIgnoringModifiers?.lowercased() ?? ""
        let typedChars = event.characters ?? ""
        let textFocused = isTextInputFocused
        let sheetOpen = anySheetOpen

        // The list has its field, which it is worked from.
        if !sheetOpen, event.window === appState.conversation.view.window, let picker = openPicker, textFocused {
            switch picker.press(event) {
            case .done: return nil
            case .escape:
                if appState.switcherVisible { appState.switcherVisible = false } else { event.window?.makeFirstResponder(nil) }
                return nil
            case nil: break
            }
        }

        // 1. 5-Step Escape Precedence (keyCode 53, unmodified)
        //    Never cancels an active streaming turn.
        if event.keyCode == 53 && flags.isEmpty {
            lastGKeyTime = nil

            // Step 1: Focused text input
            if textFocused {
                if isFindBarInputFocused {
                    NSApp.keyWindow?.makeFirstResponder(nil)
                    closeFindBar()
                } else {
                    NSApp.keyWindow?.makeFirstResponder(nil)
                }
                return nil
            }

            // A card that has the focus goes back to its own day first.
            if !sheetOpen, let page = openConversation?.view, event.window === page.window, let card = page.focusedCard {
                if !card.showOwnPage() { page.window?.makeFirstResponder(nil) }
                return nil
            }

            // Step 2: Open modal overlay / sheet
            if appState.shortcutsSheetVisible {
                appState.shortcutsSheetVisible = false
                return nil
            }
            if appState.exportSheetVisible {
                appState.exportSheetVisible = false
                return nil
            }
            if appState.snippetConfirmRequest != nil {
                appState.cancelSnippetConfirm()
                return nil
            }
            if let win = event.window, win.isSheet || win.attachedSheet != nil || win.parent != nil {
                return event
            }

            // Step 3: Open switcher
            if appState.switcherVisible {
                appState.switcherVisible = false
                return nil
            }

            // Step 4: Active find bar
            if appState.findVisible {
                closeFindBar()
                return nil
            }

            // Step 5: Normal reading state -> hide window
            hideWindow()
            return nil
        }

        // 2. Ctrl+* Bindings (Linux Viewer Parity)
        if flags == [.control] {
            lastGKeyTime = nil
            switch baseChars {
            case "q":
                hideWindow()
                return nil

            case "a":
                if textFocused {
                    NSApp.sendAction(#selector(NSText.selectAll(_:)), to: nil, from: nil)
                    return nil
                }

            case "w":
                if !textFocused {
                    hideWindow()
                    return nil
                }
                // Inside text inputs, let ComposerNSTextView / NSTextView delete word backward.
                return event

            case "f":
                toggleSearch()
                return nil

            case "e":
                if !textFocused, !appState.showsList {
                    appState.exportSheetVisible.toggle()
                    return nil
                }

            case "d":
                if !textFocused && !sheetOpen {
                    dispatchVimScroll("half_down")
                    return nil
                }

            case "u":
                if !textFocused && !sheetOpen {
                    dispatchVimScroll("half_up")
                    return nil
                }

            case "y":
                if !textFocused && !sheetOpen {
                    dispatchVimScroll("line_up")
                    return nil
                }

            case "o":
                if !textFocused && !sheetOpen {
                    dispatchVimScroll("jump_back")
                    return nil
                }

            case "i":
                if !textFocused && !sheetOpen {
                    dispatchVimScroll("jump_forward")
                    return nil
                }

            default:
                break
            }
        }

        // 3. macOS ⌘* Bindings
        if flags == [.command] {
            lastGKeyTime = nil
            switch baseChars {
            case "f":
                toggleSearch()
                return nil
            case "k":
                openSwitcher()
                return nil
            case "l":
                focusComposer()
                return nil
            case "e":
                if !appState.showsList { appState.exportSheetVisible.toggle() }
                return nil
            case "[":
                appState.showList()
                return nil
            default:
                break
            }
        }

        // ⌘⇧C — Copy Latest Answer as Markdown
        if flags == [.command, .shift] && baseChars == "c" {
            lastGKeyTime = nil
            appState.copyLatestAnswer(plain: false)
            return nil
        }

        if !sheetOpen, openPicker == nil, event.window === appState.conversation.view.window,
           appState.answers(with: event, isTyping: textFocused)
        {
            return nil
        }

        // Ignore unmodified/shifted keys while a text input is focused or when
        // Command / Control / Option modifiers are held.
        guard !textFocused, flags.isDisjoint(with: [.command, .control, .option]) else {
            return event
        }

        // 4. Sheet-Open Guards
        if sheetOpen {
            lastGKeyTime = nil
            if appState.shortcutsSheetVisible {
                if typedChars == "?" || typedChars == "q" {
                    appState.shortcutsSheetVisible = false
                    return nil
                }
                return event
            }
            if appState.exportSheetVisible {
                switch typedChars.lowercased() {
                case "q":
                    appState.exportSheetVisible = false
                    return nil
                case "1", "m":
                    appState.exportSheetVisible = false
                    Task { await performExport(format: "md") }
                    return nil
                case "2", "t":
                    appState.exportSheetVisible = false
                    Task { await performExport(format: "txt") }
                    return nil
                case "3", "h":
                    appState.exportSheetVisible = false
                    Task { await performExport(format: "html") }
                    return nil
                default:
                    return event
                }
            }
            return event
        }

        // The arrows, Return and the space are for what has the focus on a card.
        if [125, 126, 36, 76, 49].contains(event.keyCode), let page = openConversation?.view,
           event.window === page.window, page.focusedCard != nil
        {
            lastGKeyTime = nil
            return event
        }

        // 5. The list, without its field
        if let picker = openPicker, event.window === appState.conversation.view.window {
            lastGKeyTime = nil
            switch typedChars {
            case "j": picker.move(by: 1)
            case "k": picker.move(by: -1)
            case "/", "i", "h": picker.focus()
            case "?": appState.shortcutsSheetVisible = true
            case "q": if appState.switcherVisible { appState.switcherVisible = false } else { hideWindow() }
            default: return picker.press(event) == nil ? event : nil
            }
            return nil
        }

        // 6. Normal-Mode Single-Key Shortcuts (layout-safe via `event.characters` for US & German keyboards)
        if typedChars != "g" {
            lastGKeyTime = nil
        }

        // The space goes on to the page, for what has the focus there.
        if let page = openConversation?.view,
           flags.subtracting([.shift, .numericPad, .function]).isEmpty, event.window === page.window,
           page.scroll(byKey: event.keyCode, shift: flags.contains(.shift))
        {
            return event.keyCode == 49 && page.pool.hasFocus ? event : nil
        }

        switch typedChars {
        case "j":
            dispatchVimScroll("down", isRepeat: event.isARepeat)
            return nil

        case "k":
            dispatchVimScroll("up", isRepeat: event.isARepeat)
            return nil

        case "g":
            let now = Date()
            if let prev = lastGKeyTime, now.timeIntervalSince(prev) <= 0.38 {
                lastGKeyTime = nil
                dispatchVimScroll("top")
            } else {
                lastGKeyTime = now
            }
            return nil

        case "G":
            dispatchVimScroll("bottom")
            return nil

        case "/":
            openFindBar()
            return nil

        case "n", "N":
            if !appState.findQuery.isEmpty { Task { await appState.find(backwards: typedChars == "N") } }
            return nil

        case "i", "c":
            focusComposer()
            return nil

        case "I":
            appState.toggleTurnInfo()
            return nil

        case "D":
            appState.toggleDropCap()
            return nil

        case "h":
            openSwitcher()
            return nil

        case "y", "Y":
            copySelectionOrAnswer(plain: typedChars == "Y")
            return nil

        case "#":
            appState.copyActiveThreadId()
            return nil

        case "v":
            appState.saveLatestAnswerToVault()
            return nil

        case "?":
            appState.shortcutsSheetVisible = true
            return nil

        case "q":
            hideWindow()
            return nil

        default:
            return event
        }
    }

    private func dispatchVimScroll(_ action: String, isRepeat: Bool = false) {
        openConversation?.view.scroll(by: action, isRepeat: isRepeat)
    }

    /// The list that the keys are for.
    private var openPicker: ConversationPicker? {
        appState.switcherVisible ? appState.switcher : appState.showsList ? appState.library : nil
    }

    private var openConversation: ConversationModel? { openPicker == nil ? appState.conversation : nil }

    /// The list has all that the switcher has.
    private func openSwitcher() {
        if appState.switcherVisible {
            appState.switcherVisible = false
        } else if appState.showsList {
            appState.library.focus()
        } else {
            appState.switcherVisible = true
        }
    }

    private func toggleSearch() {
        if let openPicker { openPicker.focus() } else if appState.findVisible { closeFindBar() } else { openFindBar() }
    }

    private func focusComposer() {
        guard hasComposer else { return }
        appState.switcherVisible = false
        appState.triggerComposerFocus()
    }

    private func hideWindow() {
        if let onWindowCmd = appState.onWindowCommand {
            onWindowCmd(.hide)
        } else {
            NSApp.keyWindow?.orderOut(nil)
            appState.setWindowVisible(false)
        }
    }

    // MARK: - Actions (Find & Export)

    private func openFindBar() {
        if !appState.showsList { appState.findVisible = true }
    }

    private func closeFindBar() {
        appState.findVisible = false
        appState.endFind()
    }

    private func copySelectionOrAnswer(plain: Bool) {
        Task {
            if let selected = await appState.conversation.selectedText() { return appState.copyText(selected) }
            appState.copyLatestAnswer(plain: plain)
        }
    }

    private func performExport(format: String) async {
        var fields: [String: AnyCodable] = [
            "format": .string(format),
            "scope": .string("thread"),
        ]

        if let doc = appState.standaloneMarkdown {
            fields["file_path"] = .string(doc.filePath)
            fields["title"] = .string(doc.title)
            if !doc.markdown.isEmpty {
                fields["markdown"] = .string(doc.markdown)
            }
        } else if let tid = appState.selectedTurnId ?? appState.activeThread?.latestTurnId {
            fields["turn_id"] = .uint(tid)
            if let title = appState.activeThread?.title, !title.isEmpty {
                fields["title"] = .string(title)
            }
        } else {
            appState.showToast(appState.copy.action.nothingToExport, kind: .info)
            return
        }

        do {
            let reply = try await appState.bridge.send(command: "export_answer", fields: fields)
            guard let targetPath = reply?["path"]?.stringValue, !targetPath.isEmpty else {
                appState.showToast("Export failed: no file path returned", kind: .error)
                return
            }
            let filename = reply?["filename"]?.stringValue
                ?? URL(fileURLWithPath: targetPath).lastPathComponent

            appState.showToast("Exported \(filename)", kind: .success, path: targetPath)
        } catch {
            appState.showToast("Export failed: \(error.localizedDescription)", kind: .error)
        }
    }

    private func toastIcon(_ kind: ToastItem.Kind) -> String {
        switch kind {
        case .info: return "info.circle.fill"
        case .success: return "checkmark.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .error: return "xmark.octagon.fill"
        }
    }

    private func toastStyle(_ kind: ToastItem.Kind) -> AnyShapeStyle {
        switch kind {
        case .info, .warning: return AnyShapeStyle(.accentText)
        case .success: return AnyShapeStyle(Color.success)
        case .error: return AnyShapeStyle(Color.failure)
        }
    }
}

/// The composer with its face, which is another one each time that it comes.
private struct WindowComposer: View {
    let appState: AppState
    let onHeightChanged: (ComposerHeight) -> Void
    @State private var stage = ComposerStage()

    var body: some View {
        FloatingComposerView(appState: appState, stage: stage, onHeightChanged: onHeightChanged)
            .background { ComposerFace(stage, accent: appState.themeManager.accent, isOnPaper: true).padding(.top, -WaveBar.room) }
            // The list of conversations has none.
            .onDisappear { appState.voice?.cancelDictation(into: appState) }
    }
}
