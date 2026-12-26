import AppKit
import SwiftUI
import ViewerShared

/// The prompt that floats over whatever is open: the composer of the window, and the answer.
///
/// It takes the keyboard but never makes this app the active one, so that the app below stays the one
/// that a request is about. Closing it leaves the thread running.
@MainActor
final class PromptController {
    /// Not that of the window, which shows another thread at the same time.
    let appState: AppState
    private let presentation = PromptPresentation()
    private let router = CanvasBridgeRouter()
    private var panel: PromptPanel?
    private var focusLoss: (any NSObjectProtocol)?
    private var openedAt = Date.distantPast
    private var tookFocusBack = false

    init(notifications: NotificationService, openInWindow: @escaping (OpenRequest) -> Void) {
        appState = AppState(notifications: notifications, isPrompt: true)
        appState.onOpenInWindow = { [weak self] request in
            self?.close()
            openInWindow(request)
        }
    }

    func prepare(_ request: OpenRequest) async {
        if request.config != nil || request.socket != nil || request.stateDir != nil {
            await appState.bridge.reconfigure(
                configPath: request.config, socketPath: request.socket, stateDir: request.stateDir
            )
        }
        if !appState.isBooted { await appState.boot() }
        if panel == nil { makePanel() }
    }

    /// Always a new prompt, with what was typed last and not sent. A thread it still shows goes on
    /// without it.
    func open() {
        guard let panel else { return }
        if !presentation.isOpen || appState.hasThread { appState.leaveThread() }
        if !presentation.isOpen {
            if let frame = Self.frame() { panel.setFrame(frame, display: false) }
            presentation.isOpen = true
            openedAt = .now
            tookFocusBack = false
        }
        panel.makeKeyAndOrderFront(nil)
        appState.triggerComposerFocus()
    }

    func close() {
        guard presentation.isOpen else { return }
        presentation.isOpen = false
        let closing = presentation.closing
        Task {
            // Until it is out of sight.
            try? await Task.sleep(for: .seconds(PromptPresentation.fade))
            guard !presentation.isOpen, closing == presentation.closing else { return }
            panel?.orderOut(nil)
            appState.leaveThread()
        }
    }

    /// Where the picker of DarwinShims is (`SessionManager.updatePanelGeometry`), which opens with the
    /// neighboring keys. Below that is room for the answer.
    private static func frame() -> NSRect? {
        let pointer = NSEvent.mouseLocation
        let screens = NSScreen.screens
        guard let room = (screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main)?.visibleFrame
        else { return nil }
        let picker = NSSize(width: 640, height: 420)
        let top = room.minY + (room.height - picker.height) * 0.65 + picker.height
        let margin = PromptView.margin
        return NSRect(
            x: room.midX - picker.width / 2 - margin, y: room.minY,
            width: picker.width + 2 * margin, height: top + margin - room.minY
        )
    }

    private func makePanel() {
        appState.themeManager.startObservingSystemAppearance()
        appState.onCanvasEvent = { [router] type, payload in
            router.routeAppStateEvent(type: type, payload: payload, selectedTab: .threads)
        }
        let panel = PromptPanel(onClose: { [weak self] in self?.close() })
        let host = NSHostingView(rootView: PromptView(appState: appState, router: router, presentation: presentation))
        host.sizingOptions = []
        panel.contentView = host
        if let frame = Self.frame() { panel.setFrame(frame, display: false) }
        focusLoss = NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification, object: panel, queue: .main
        ) { [weak self] _ in
            // Once it is known what has the focus now: the choice of a file to attach takes it too.
            Task { @MainActor in self?.closeUnlessFocused() }
        }
        self.panel = panel
    }

    /// Whatever else gets the keyboard closes it, so that two overlays are never open together.
    private func closeUnlessFocused() {
        guard let panel, presentation.isOpen, !panel.isKeyWindow, NSApp.modalWindow == nil else { return }
        // An overlay that closes for this one gives the focus back to its app, and that can come after.
        if !tookFocusBack, Date.now.timeIntervalSince(openedAt) < 0.6 {
            tookFocusBack = true
            panel.makeKeyAndOrderFront(nil)
            return
        }
        close()
    }
}

@MainActor
@Observable
final class PromptPresentation {
    static let fade = 0.22

    var isOpen = false {
        didSet { if !isOpen { closing += 1 } }
    }

    private(set) var closing = 0
}

extension NSEvent {
    /// Selects everything, as ⌘A does.
    var isControlA: Bool {
        modifierFlags.intersection([.command, .control, .option, .shift]) == .control
            && charactersIgnoringModifiers?.lowercased() == "a"
    }
}

private final class PromptPanel: NSPanel {
    private let onClose: () -> Void

    init(onClose: @escaping () -> Void) {
        self.onClose = onClose
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isFloatingPanel = true
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        isOpaque = false
        backgroundColor = .clear
        // The glass has its own.
        hasShadow = false
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        title = "Ask Computer"
    }

    override var canBecomeKey: Bool { true }

    /// Escape closes it from wherever the focus is, unless it ends a composed character.
    override func sendEvent(_ event: NSEvent) {
        let isComposing = (firstResponder as? NSTextInputClient)?.hasMarkedText() == true
        if event.type == .keyDown, event.keyCode == 53, !isComposing {
            onClose()
            return
        }
        // Whoever has Ctrl act as Command has that done by the app in front, which this never is. The
        // text system would move the cursor to the start of the line.
        if event.type == .keyDown, event.isControlA, !isComposing {
            firstResponder?.tryToPerform(#selector(NSText.selectAll(_:)), with: nil)
            return
        }
        super.sendEvent(event)
    }
}
