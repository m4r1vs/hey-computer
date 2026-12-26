import AppKit
import SwiftUI
import ViewerShared

// MARK: - Rich Action Toast (Supports "Reveal in Finder" for Exports)

private struct ActionToast: Identifiable, Equatable {
    let id = UUID()
    let kind: ToastItem.Kind
    let message: String
    let revealFilePath: String?
}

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

// MARK: - MainSplitView

public struct MainSplitView: View {
    @Bindable var appState: AppState

    @Environment(\.colorScheme) private var colorScheme
    @State private var columnVisibility: NavigationSplitViewVisibility
    @State private var router = CanvasBridgeRouter()
    @State private var keyMonitor = ViewerKeyMonitor()
    @State private var recallFocusTrigger: Int = 0
    @State private var selectedCodingSessionId: String?
    @State private var composerHeight: CGFloat = 112
    @State private var actionToasts: [ActionToast] = []
    @State private var isExportingPDF: Bool = false
    @State private var lastGKeyTime: Date?
    @State private var waveMotion: WaveMotion?

    private let topChromeInset: CGFloat = 52

    public init(appState: AppState) {
        self.appState = appState
        self._columnVisibility = State(
            initialValue: appState.sidebarVisible ? .all : .detailOnly
        )
    }

    private var isDark: Bool {
        colorScheme == .dark
    }

    private var accentColor: Color {
        FlexokiPalette.primaryAccent(for: appState.themeManager)
    }

    private var isThreadOrMarkdownActive: Bool {
        appState.selectedTab == .threads
    }

    private var computedBottomInset: CGFloat {
        // Ensure canvas prose always clears the floating Liquid Glass composer dock.
        max(120, composerHeight + 34)
    }

    private var hasExportableContent: Bool {
        appState.activeThread != nil
            || appState.standaloneMarkdown != nil
            || appState.selectedSchedule?.latestTurn != nil
    }

    private var exportDocumentTitle: String {
        if let doc = appState.standaloneMarkdown, !doc.title.isEmpty {
            return doc.title
        }
        if let thread = appState.activeThread, !thread.title.isEmpty {
            return thread.title
        }
        if let sched = appState.selectedSchedule {
            return sched.summary.title.isEmpty ? sched.summary.name : sched.summary.title
        }
        return "Ask Computer"
    }

    private var nativeWindowTitle: String {
        let subtitle: String
        switch appState.selectedTab {
        case .threads:
            if let doc = appState.standaloneMarkdown, !doc.title.isEmpty {
                subtitle = doc.title
            } else if let thread = appState.activeThread, !thread.title.isEmpty {
                subtitle = thread.title
            } else {
                subtitle = ""
            }
        case .projects:
            subtitle = appState.selectedProject?.summary.title ?? "Projects"
        case .schedules:
            subtitle = appState.selectedSchedule?.summary.title ?? "Schedules"
        case .memory:
            subtitle = "Durable Memory"
        case .coding:
            subtitle = "Coding Sessions"
        }
        let trimmed = subtitle.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty || trimmed == "Ask Computer" {
            return "Ask Computer"
        }
        return "Ask Computer — \(trimmed)"
    }

    public var body: some View {
        NavigationSplitView(columnVisibility: $columnVisibility) {
            SidebarView(
                appState: appState,
                recallFocusTrigger: recallFocusTrigger,
                selectedCodingSessionId: $selectedCodingSessionId
            )
        } detail: {
            detailContainer
        }
        .navigationSplitViewStyle(.balanced)
        .navigationTitle(nativeWindowTitle)
        .sheet(item: $appState.snippetConfirmRequest) { request in
            SnippetConfirmSheet(
                request: request,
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
            ShortcutsSheetView(accentColor: accentColor) {
                appState.shortcutsSheetVisible = false
            }
        }
        .sheet(isPresented: $appState.exportSheetVisible) {
            ExportSheetView(
                documentTitle: exportDocumentTitle,
                hasExportableContent: hasExportableContent,
                accentColor: accentColor,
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
            wireCanvasRouter()
            appState.themeManager.syncSystemColorScheme(colorScheme)
            columnVisibility = appState.sidebarVisible ? .all : .detailOnly
            syncWindowTitle(nativeWindowTitle)
            installKeyMonitor()
        }
        .onDisappear {
            keyMonitor.stop()
        }
        .task(id: appState.bootFlags.assetsDir) {
            waveMotion = CanvasAssetResolver.turnLook(bootAssetsDir: appState.bootFlags.assetsDir)
                .flatMap { try? WaveMotion(turnLook: $0) }
        }
        .onChange(of: nativeWindowTitle) { _, nextTitle in
            syncWindowTitle(nextTitle)
        }
        .onChange(of: colorScheme) { _, nextScheme in
            appState.themeManager.syncSystemColorScheme(nextScheme)
        }
        .onChange(of: appState.sidebarVisible) { _, visible in
            let target: NavigationSplitViewVisibility = visible ? .all : .detailOnly
            if columnVisibility != target {
                withAnimation(.easeInOut(duration: 0.2)) {
                    columnVisibility = target
                }
            }
        }
        .onChange(of: columnVisibility) { _, newVisibility in
            let isOpen = (newVisibility != .detailOnly)
            if appState.sidebarVisible != isOpen {
                appState.sidebarVisible = isOpen
            }
        }
        .onChange(of: appState.isBooted) { _, booted in
            if booted && appState.projects.isEmpty {
                Task { await appState.loadProjects() }
            }
        }
        .onChange(of: appState.selectedTab) { _, nextTab in
            if appState.findVisible && (nextTab == .memory || nextTab == .coding) {
                closeFindBar()
            }
        }
    }

    // MARK: - Detail Area

    private var detailContainer: some View {
        ZStack(alignment: .bottom) {
            // Extends behind both the detail canvas and macOS 27's floating Liquid Glass
            // sidebar & toolbar chrome.
            WindowGlass(isDark: isDark)
                .ignoresSafeArea()

            // Primary editorial WKWebView canvas — kept mounted across tab switches
            // so active streaming turns & scroll positions are never destroyed.
            // Only ignore top & bottom safe areas so macOS 27's floating Liquid Glass
            // sidebar never overlaps Markdown prose on the leading edge.
            CanvasWebView(
                appState: appState,
                router: router,
                role: .primary,
                topInset: topChromeInset,
                bottomInset: computedBottomInset,
                isHidden: !isThreadOrMarkdownActive
            )
            .ignoresSafeArea(edges: [.top, .bottom])
            .opacity(isThreadOrMarkdownActive ? 1 : 0)
            .allowsHitTesting(isThreadOrMarkdownActive)
            .accessibilityHidden(!isThreadOrMarkdownActive)

            // Section-specific native detail views
            switch appState.selectedTab {
            case .threads:
                EmptyView()
            case .projects:
                ProjectDetailView(appState: appState, router: router)
            case .schedules:
                ScheduleDetailView(appState: appState, router: router)
            case .memory:
                MemoryEditorView(appState: appState)
            case .coding:
                CodingSessionsView(
                    appState: appState,
                    selectedSessionId: $selectedCodingSessionId
                )
            }

            // Smooth progressive top-edge blur behind the native macOS titlebar so
            // scrolling prose dissolves softly without competing with the window title.
            topTitlebarProgressiveBlur
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                .ignoresSafeArea(edges: [.top])
                .allowsHitTesting(false)
                .accessibilityHidden(true)

            // Bottom floating Liquid Glass composer (Threads / Standalone Markdown mode)
            if isThreadOrMarkdownActive {
                FloatingComposerView(appState: appState) { measured in
                    if abs(composerHeight - measured) > 1 {
                        composerHeight = measured
                        router.setPrimaryInsets(top: topChromeInset, bottom: measured + 34)
                    }
                }
                .background {
                    if let waveMotion {
                        GlassWave(
                            motion: waveMotion, palette: appState.themeManager.effectivePalette,
                            isWorking: appState.isWorking, stepCount: appState.stepCount
                        )
                            .padding(1)
                    }
                }
                .padding(.horizontal, 20)
                .padding(.bottom, 16)
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }

            // Top overlays: floating glass toasts (top-center) & floating find bar (top-trailing)
            VStack(spacing: 0) {
                ZStack(alignment: .top) {
                    toastOverlay
                        .frame(maxWidth: .infinity, alignment: .top)

                    if appState.findVisible {
                        HStack {
                            Spacer()
                            FloatingFindBar(
                                appState: appState,
                                router: router,
                                onClose: closeFindBar
                            )
                        }
                        .transition(.move(edge: .top).combined(with: .opacity))
                    }
                }
                .padding(.top, 12)
                .padding(.horizontal, 18)

                Spacer()
            }
            .allowsHitTesting(appState.findVisible || !appState.toasts.isEmpty || !actionToasts.isEmpty || isExportingPDF)
        }
        .animation(.spring(response: 0.28, dampingFraction: 0.88), value: appState.findVisible)
        .animation(.spring(response: 0.28, dampingFraction: 0.88), value: appState.toasts.count)
        .animation(.spring(response: 0.28, dampingFraction: 0.88), value: actionToasts.count)
    }

    // MARK: - Top Titlebar Progressive Blur

    private var topTitlebarProgressiveBlur: some View {
        let paper = FlexokiPalette.paperBackground(isDark: isDark)

        return ZStack {
            Rectangle()
                .fill(.ultraThinMaterial)
                .mask(
                    LinearGradient(
                        stops: [
                            .init(color: .black, location: 0.0),
                            .init(color: .black.opacity(0.95), location: 0.42),
                            .init(color: .black.opacity(0.45), location: 0.68),
                            .init(color: .clear, location: 1.0),
                        ],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                )

            LinearGradient(
                stops: [
                    .init(color: paper.opacity(isDark ? 0.82 : 0.86), location: 0.0),
                    .init(color: paper.opacity(isDark ? 0.62 : 0.68), location: 0.45),
                    .init(color: paper.opacity(isDark ? 0.22 : 0.24), location: 0.72),
                    .init(color: .clear, location: 1.0),
                ],
                startPoint: .top,
                endPoint: .bottom
            )
        }
        .frame(maxWidth: .infinity)
        .frame(height: 84)
    }

    // MARK: - Floating Liquid Glass Toast Stack

    private var toastOverlay: some View {
        VStack(spacing: 8) {
            if isExportingPDF {
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        ProgressView()
                            .controlSize(.small)
                        Text("Rendering PDF…")
                            .font(.system(size: 12.5, weight: .medium))
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .glassEffect(.regular, in: .capsule)
                    .overlay(
                        Capsule()
                            .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                    )
                }
                .transition(.move(edge: .top).combined(with: .opacity))
            }

            ForEach(actionToasts) { toast in
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        Image(systemName: toastIcon(toast.kind))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(toastColor(toast.kind))

                        Text(toast.message)
                            .font(.system(size: 12.5, weight: .medium))
                            .lineLimit(2)

                        if let path = toast.revealFilePath, !path.isEmpty {
                            Button("Reveal in Finder") {
                                let url = URL(fileURLWithPath: path)
                                NSWorkspace.shared.activateFileViewerSelecting([url])
                            }
                            .font(.system(size: 11.5, weight: .semibold))
                            .foregroundStyle(accentColor)
                            .buttonStyle(.plain)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 3)
                            .background(accentColor.opacity(isDark ? 0.18 : 0.12))
                            .clipShape(Capsule())
                        }

                        Button {
                            dismissActionToast(toast.id)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 10, weight: .bold))
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .glassEffect(.regular, in: .capsule)
                    .overlay(
                        Capsule()
                            .stroke(FlexokiPalette.subtleBorder(isDark: isDark), lineWidth: 1)
                    )
                    .shadow(color: .black.opacity(isDark ? 0.28 : 0.08), radius: 12, y: 4)
                }
                .transition(.move(edge: .top).combined(with: .opacity))
            }

            ForEach(appState.toasts) { toast in
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        Image(systemName: toastIcon(toast.kind))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(toastColor(toast.kind))

                        Text(toast.message)
                            .font(.system(size: 12.5, weight: .medium))
                            .lineLimit(2)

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
                    .glassEffect(.regular, in: .capsule)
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

    private func syncWindowTitle(_ title: String) {
        if appState.windowTitle != title {
            appState.windowTitle = title
        }
        appState.onWindowCommand?(.setTitle(title))
    }

    // MARK: - Canvas Router Wiring

    private func wireCanvasRouter() {
        appState.onCanvasEvent = { [weak appState] type, payload in
            guard let appState else { return }
            router.routeAppStateEvent(type: type, payload: payload, selectedTab: appState.selectedTab)
        }
        if appState.isCanvasReady {
            appState.flushPendingCanvasEvents()
        }
    }

    // MARK: - Global Keyboard Shortcuts (Linux-Parity Vim Normal Mode + macOS Commands)

    private func installKeyMonitor() {
        keyMonitor.start { event in
            handleKeyEvent(event)
        }
    }

    private var isTextInputFocused: Bool {
        if appState.isWebViewInputFocused {
            return true
        }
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
        return field.placeholderString == "Find in page…"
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
                    appState.isWebViewInputFocused = false
                    appState.dispatchCanvasEvent("blur_editable")
                }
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

            // Step 3: Open sidebar
            if appState.sidebarVisible {
                appState.sidebarVisible = false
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

            case "w":
                if !textFocused {
                    hideWindow()
                    return nil
                }
                // Inside text inputs, let ComposerNSTextView / NSTextView delete word backward.
                return event

            case "s":
                if appState.selectedTab == .memory || appState.selectedTab == .projects {
                    Task { await appState.triggerSaveActiveMemory() }
                    return nil
                }

            case "f":
                if appState.sidebarVisible && appState.selectedTab == .threads {
                    recallFocusTrigger += 1
                } else {
                    openFindBar()
                }
                return nil

            case "n":
                if appState.sidebarVisible && appState.selectedTab != .memory {
                    appState.moveSidebarSelection(delta: 1)
                    return nil
                }

            case "p":
                if appState.sidebarVisible && appState.selectedTab != .memory {
                    appState.moveSidebarSelection(delta: -1)
                    return nil
                }

            case "e":
                if !textFocused {
                    appState.exportSheetVisible.toggle()
                    return nil
                }

            case "d":
                if !textFocused && !appState.sidebarVisible && !sheetOpen {
                    dispatchVimScroll("half_down")
                    return nil
                }

            case "u":
                if !textFocused && !appState.sidebarVisible && !sheetOpen {
                    dispatchVimScroll("half_up")
                    return nil
                }

            case "y":
                if !textFocused && !appState.sidebarVisible && !sheetOpen {
                    dispatchVimScroll("line_up")
                    return nil
                }

            case "o":
                if !textFocused && !appState.sidebarVisible && !sheetOpen {
                    dispatchVimScroll("jump_back")
                    return nil
                }

            case "i":
                if !textFocused && !appState.sidebarVisible && !sheetOpen {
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
            case "n":
                appState.startNewThread(focusComposer: true)
                return nil
            case "f":
                toggleFindBar()
                return nil
            case "k":
                appState.selectedTab = .threads
                appState.sidebarVisible = true
                recallFocusTrigger += 1
                return nil
            case "l":
                appState.selectedTab = .threads
                appState.triggerComposerFocus()
                return nil
            case "e":
                appState.exportSheetVisible.toggle()
                return nil
            case "s":
                if appState.selectedTab == .projects && !appState.projectMemoryDirty {
                    Task { await appState.triggerSaveActiveMemory() }
                    return event
                }
                Task { await appState.triggerSaveActiveMemory() }
                return nil
            case "1":
                appState.selectedTab = .threads
                return nil
            case "2":
                appState.selectedTab = .projects
                return nil
            case "3":
                appState.selectedTab = .schedules
                return nil
            case "4":
                appState.selectedTab = .memory
                return nil
            case "5":
                appState.selectedTab = .coding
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
                case "4", "p":
                    appState.exportSheetVisible = false
                    Task { await performExport(format: "pdf") }
                    return nil
                default:
                    return event
                }
            }
            return event
        }

        // 5. Sidebar-Open Navigation
        if appState.sidebarVisible {
            lastGKeyTime = nil

            // DownArrow (125) / UpArrow (126) / Enter (36, 76)
            if event.keyCode == 125 {
                appState.moveSidebarSelection(delta: 1)
                return nil
            }
            if event.keyCode == 126 {
                appState.moveSidebarSelection(delta: -1)
                return nil
            }
            if event.keyCode == 36 || event.keyCode == 76 {
                Task {
                    await appState.activateSidebarSelection()
                    if appState.selectedTab == .threads {
                        appState.sidebarVisible = false
                    }
                }
                return nil
            }

            switch typedChars {
            case "h":
                if appState.selectedTab != .threads {
                    appState.selectedTab = .threads
                } else {
                    appState.sidebarVisible = false
                }
                return nil
            case "p":
                if appState.selectedTab != .projects {
                    appState.selectedTab = .projects
                } else {
                    appState.sidebarVisible = false
                }
                return nil
            case "s":
                if appState.selectedTab != .schedules {
                    appState.selectedTab = .schedules
                } else {
                    appState.sidebarVisible = false
                }
                return nil
            case "m", "M":
                appState.selectedTab = .memory
                return nil
            case "/":
                if appState.selectedTab == .threads {
                    recallFocusTrigger += 1
                    return nil
                }
            case "j":
                appState.moveSidebarSelection(delta: 1)
                return nil
            case "k":
                appState.moveSidebarSelection(delta: -1)
                return nil
            case "q":
                appState.sidebarVisible = false
                return nil
            case "?":
                appState.shortcutsSheetVisible = true
                return nil
            default:
                break
            }
            return event
        }

        // 6. Normal-Mode Single-Key Shortcuts (layout-safe via `event.characters` for US & German keyboards)
        if typedChars != "g" {
            lastGKeyTime = nil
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
            if !appState.findQuery.isEmpty {
                let backwards = (typedChars == "N")
                let query = appState.findQuery
                let tab = appState.selectedTab
                Task {
                    _ = await router.find(query: query, backwards: backwards, selectedTab: tab)
                }
            }
            return nil

        case "i", "c":
            appState.selectedTab = .threads
            appState.triggerComposerFocus()
            return nil

        case "I":
            appState.toggleTurnInfo()
            return nil

        case "D":
            appState.toggleDropCap()
            return nil

        case "h":
            appState.selectedTab = .threads
            appState.sidebarVisible = true
            return nil

        case "p":
            appState.selectedTab = .projects
            appState.sidebarVisible = true
            return nil

        case "s":
            appState.selectedTab = .schedules
            appState.sidebarVisible = true
            return nil

        case "m", "M":
            appState.selectedTab = .memory
            appState.sidebarVisible = false
            return nil

        case "y", "Y":
            appState.dispatchCanvasEvent("copy_selection_or_answer", payload: [
                "plain": .bool(typedChars == "Y"),
            ])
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
        var payload: [String: AnyCodable] = ["action": .string(action)]
        if isRepeat {
            payload["repeat"] = .bool(true)
        }
        appState.dispatchCanvasEvent("vim_scroll", payload: payload)
    }

    private func hideWindow() {
        if let onWindowCmd = appState.onWindowCommand {
            onWindowCmd(.hide)
        } else {
            NSApp.keyWindow?.orderOut(nil)
            appState.setWindowVisible(false)
        }
    }

    // MARK: - Actions (Find & Export + Offscreen PDF)

    private func openFindBar() {
        guard appState.selectedTab == .threads || appState.selectedTab == .projects || appState.selectedTab == .schedules else {
            return
        }
        appState.findVisible = true
    }

    private func toggleFindBar() {
        guard appState.selectedTab == .threads || appState.selectedTab == .projects || appState.selectedTab == .schedules else {
            return
        }
        if appState.findVisible {
            closeFindBar()
        } else {
            appState.findVisible = true
        }
    }

    private func closeFindBar() {
        appState.findVisible = false
        router.clearFind(selectedTab: appState.selectedTab)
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
        } else if let thread = appState.activeThread, !thread.turns.isEmpty {
            let encodedTurns: [AnyCodable] = thread.turns.map { turn in
                .object([
                    "prompt": .string(turn.prompt),
                    "hidePrompt": .bool(turn.hidePrompt),
                    "createdAt": .string(turn.createdAt),
                    "profile": .string(turn.profile),
                    "lane": .string(turn.lane),
                    "markdown": .string(turn.markdown),
                ])
            }
            fields["turns"] = .array(encodedTurns)
            fields["title"] = .string(thread.title)
        } else if let sched = appState.selectedSchedule, let turn = sched.latestTurn {
            if let tid = turn.turnId {
                fields["turn_id"] = .uint(tid)
            } else {
                fields["markdown"] = .string(turn.markdown)
            }
            fields["title"] = .string(sched.summary.title.isEmpty ? sched.summary.name : sched.summary.title)
        } else {
            appState.showToast("Nothing to export yet", kind: .info)
            return
        }

        do {
            let reply = try await appState.bridge.send(command: "export_answer", fields: fields)
            guard let targetPath = reply?["path"]?.stringValue, !targetPath.isEmpty else {
                appState.showToast("Export failed: bridge did not return a file path", kind: .error)
                return
            }
            let filename = reply?["filename"]?.stringValue
                ?? URL(fileURLWithPath: targetPath).lastPathComponent

            if format.lowercased() == "pdf" {
                guard let html = reply?["html"]?.stringValue, !html.isEmpty else {
                    appState.showToast("PDF export failed: missing print HTML", kind: .error)
                    return
                }
                isExportingPDF = true
                defer { isExportingPDF = false }

                let exporter = OffscreenPDFExporter()
                let pdfBytes = try await exporter.renderHTMLToPDF(html: html, appState: appState)
                let targetURL = URL(fileURLWithPath: targetPath)
                try pdfBytes.write(to: targetURL, options: .atomic)

                showActionToast(
                    "Exported \(filename)",
                    kind: .success,
                    revealFilePath: targetPath,
                    duration: .seconds(6)
                )
            } else {
                showActionToast(
                    "Exported \(filename)",
                    kind: .success,
                    revealFilePath: targetPath,
                    duration: .seconds(5)
                )
            }
        } catch {
            appState.showToast("Export failed: \(error.localizedDescription)", kind: .error)
        }
    }

    private func showActionToast(
        _ message: String,
        kind: ToastItem.Kind,
        revealFilePath: String? = nil,
        duration: Duration = .seconds(5)
    ) {
        let toast = ActionToast(kind: kind, message: message, revealFilePath: revealFilePath)
        actionToasts.append(toast)
        if actionToasts.count > 3 {
            actionToasts.removeFirst(actionToasts.count - 3)
        }
        let toastId = toast.id
        Task { @MainActor in
            try? await Task.sleep(for: duration)
            dismissActionToast(toastId)
        }
    }

    private func dismissActionToast(_ id: UUID) {
        actionToasts.removeAll { $0.id == id }
    }

    private func toastIcon(_ kind: ToastItem.Kind) -> String {
        switch kind {
        case .info: return "info.circle.fill"
        case .success: return "checkmark.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .error: return "xmark.octagon.fill"
        }
    }

    private func toastColor(_ kind: ToastItem.Kind) -> Color {
        switch kind {
        case .info: return accentColor
        case .success: return FlexokiPalette.semanticGreen(isDark: isDark)
        case .warning: return FlexokiPalette.semanticOrange(isDark: isDark)
        case .error: return FlexokiPalette.semanticRed(isDark: isDark)
        }
    }
}
