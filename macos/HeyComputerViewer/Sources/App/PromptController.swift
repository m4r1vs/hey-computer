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
    private var panel: PromptPanel?
    private var focusLoss: (any NSObjectProtocol)?
    private var openedAt = Date.distantPast
    private var tookFocusBack = false

    convenience init(notifications: NotificationService, openInWindow: @escaping (OpenRequest) -> Void) {
        self.init(appState: AppState(notifications: notifications, isPrompt: true), openInWindow: openInWindow)
    }

    init(appState: AppState, openInWindow: @escaping (OpenRequest) -> Void) {
        self.appState = appState
        appState.isInFront = { [weak self] in self?.presentation.isOpen == true }
        appState.onOpenInWindow = { [weak self] request in
            self?.close()
            openInWindow(request)
        }
    }

    var isOpen: Bool { presentation.isOpen }
    var hasFocus: Bool { isOpen && panel.map(Self.hasFocus) == true }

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
    func open(_ context: AskContext? = nil) {
        guard let panel else { return }
        if !presentation.isOpen || appState.hasThread { appState.leaveThread() }
        let paths = context?.attachments ?? []
        let files = Self.copies(of: paths)
        appState.setAskContext(context, attachments: files)
        if files.count < paths.count {
            appState.showToast(appState.copy.composer.notAttached, kind: .error)
        }
        if !presentation.isOpen {
            if let frame = Self.frame() { panel.setFrame(frame, display: false) }
            presentation.isOpen = true
            openedAt = .now
            tookFocusBack = false
        }
        panel.makeKeyAndOrderFront(nil)
        appState.triggerComposerFocus()
    }

    /// The program that asks may delete its files once the prompt is open. A copy takes no space on APFS.
    private static func copies(of paths: [String]) -> [ComposerAttachment] {
        let files = FileManager.default
        return paths.compactMap { path in
            let folder = files.temporaryDirectory.appending(path: "hey-computer-ask-\(UUID().uuidString)")
            let source = URL(fileURLWithPath: path).resolvingSymlinksInPath()
            let copy = folder.appending(path: source.lastPathComponent)
            do {
                try files.createDirectory(
                    at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700]
                )
                try files.copyItem(at: source, to: copy)
            } catch {
                return nil
            }
            return ComposerAttachment(fileURL: copy)
        }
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

    /// All the height there is. The prompt has its place in it, and what is clear lets clicks through.
    private static func frame() -> NSRect? {
        let pointer = NSEvent.mouseLocation
        let screens = NSScreen.screens
        guard let room = (screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main)?.visibleFrame
        else { return nil }
        let width = PromptView.width + 2 * PromptView.margin
        return NSRect(x: (room.midX - width / 2).rounded(), y: room.minY, width: width, height: room.height)
    }

    private func makePanel() {
        appState.themeManager.startObservingSystemAppearance()
        let panel = PromptPanel(title: appState.copy.ask.action, onKey: { [weak self] event in
            guard let self else { return false }
            if event.keyCode != 53 { return self.appState.answers(with: event, isTyping: self.panel?.firstResponder is NSText) }
            // A card that shows another day goes back to its own first.
            if self.appState.conversation.view.focusedCard?.showOwnPage() != true { self.close() }
            return true
        })
        let host = NSHostingView(rootView: PromptView(appState: appState, presentation: presentation))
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

    /// Itself, or by what it has opened: a picture of a card is a sheet, and to choose a file is modal.
    static func hasFocus(_ panel: NSWindow) -> Bool {
        panel.isKeyWindow || panel.attachedSheet != nil || NSApp.modalWindow != nil
    }

    /// Whatever else gets the keyboard closes it, so that two overlays are never open together.
    private func closeUnlessFocused() {
        guard let panel, presentation.isOpen, !Self.hasFocus(panel) else { return }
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

/// A window over the one in front, which stays that.
final class PromptPanel: NSPanel {
    /// True for a key that it has taken, before the field gets it.
    private let onKey: (NSEvent) -> Bool

    init(title: String, onKey: @escaping (NSEvent) -> Bool) {
        self.onKey = onKey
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
        self.title = title
    }

    override var canBecomeKey: Bool { true }

    /// Escape closes it from wherever the focus is, unless it ends a composed character.
    override func sendEvent(_ event: NSEvent) {
        let isComposing = (firstResponder as? NSTextInputClient)?.hasMarkedText() == true
        guard event.type == .keyDown, !isComposing else {
            super.sendEvent(event)
            return
        }
        if !onKey(event), !handleControl(event) {
            super.sendEvent(event)
        }
    }

    /// Ctrl does here what Command does.
    ///
    /// A hotkey daemon can do that for all apps, but it goes by the app in front, which this never is.
    /// So the same key arrives as Ctrl or as Command, depending on what is open below, and both have to
    /// mean the same. Of what the text system does with Ctrl, only the keys of `kept` remain.
    private func handleControl(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .control, .option, .shift])
        let key = event.charactersIgnoringModifiers?.lowercased() ?? ""

        if flags == .control || flags == .command {
            switch key {
            case "w": return perform(#selector(NSResponder.deleteWordBackward(_:)))
            case "k": return perform(#selector(NSResponder.deleteToEndOfParagraph(_:)))
            default: break
            }
        }
        guard flags.contains(.control), flags.isDisjoint(with: [.command, .option]) else { return false }

        // By word, as Option does: left, right, backspace and delete.
        if flags == .control, [123, 124, 51, 117].contains(event.keyCode) {
            guard let word = event.replacingControl(with: .option) else { return false }
            super.sendEvent(word)
            return true
        }
        guard key.count == 1, "a"..."z" ~= key, !Self.kept.contains(key) else { return false }
        switch (key, flags) {
        case ("a", .control): return perform(#selector(NSText.selectAll(_:)))
        case ("c", .control): return perform(#selector(NSText.copy(_:)))
        case ("v", .control): return perform(#selector(NSText.paste(_:)))
        case ("x", .control): return perform(#selector(NSText.cut(_:)))
        case ("z", .control): return perform(Selector(("undo:")))
        case ("z", _): return perform(Selector(("redo:")))
        case ("o", .control):
            if let command = event.replacingControl(with: .command) { performKeyEquivalent(with: command) }
            return true
        default: return true
        }
    }

    /// End of the line, delete forward and backward, and put back what Ctrl+K deleted.
    private static let kept: Set<String> = ["d", "e", "h", "y"]

    /// Not by the menu, which knows of an active app only.
    private func perform(_ action: Selector) -> Bool {
        // Else undoing a deletion takes back what was typed before it as well.
        (firstResponder as? NSTextView)?.breakUndoCoalescing()
        firstResponder?.tryToPerform(action, with: nil)
        return true
    }
}

private extension NSEvent {
    func replacingControl(with modifier: NSEvent.ModifierFlags) -> NSEvent? {
        let key = charactersIgnoringModifiers ?? ""
        return NSEvent.keyEvent(
            with: type, location: locationInWindow,
            modifierFlags: modifierFlags.subtracting(.control).union(modifier),
            timestamp: timestamp, windowNumber: windowNumber, context: nil,
            characters: key, charactersIgnoringModifiers: key, isARepeat: isARepeat, keyCode: keyCode
        )
    }
}
