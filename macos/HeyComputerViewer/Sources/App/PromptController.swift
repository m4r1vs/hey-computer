import AppKit
import SwiftUI
import ViewerLook
import ViewerShared

/// The prompt that floats over whatever is open: the composer of the window, and the answer.
///
/// It takes the keyboard but never makes this app the active one, so that the app below stays the one
/// that a request is about. Closing it leaves the thread running.
@MainActor
final class PromptController {
    /// Not that of the window, which shows another thread at the same time.
    let appState: AppState
    private let scene = PromptScene()
    /// The face in the menu bar, where the prompt comes from.
    private let menuBar: any MenuBarFace
    private var panel: PromptPanel?
    private var focusLoss: (any NSObjectProtocol)?
    private var openedAt = Date.distantPast
    private var tookFocusBack = false

    convenience init(
        notifications: NotificationService, menuBar: any MenuBarFace, openInWindow: @escaping (OpenRequest) -> Void
    ) {
        self.init(appState: AppState(notifications: notifications, isPrompt: true), menuBar: menuBar, openInWindow: openInWindow)
    }

    init(appState: AppState, menuBar: any MenuBarFace, openInWindow: @escaping (OpenRequest) -> Void) {
        (self.appState, self.menuBar) = (appState, menuBar)
        appState.isInFront = { [weak self] in self?.scene.isOpen == true }
        appState.onOpenInWindow = { [weak self] request in
            self?.close()
            openInWindow(request)
        }
    }

    var isOpen: Bool { scene.isOpen }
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
        guard panel != nil else { return }
        if !scene.isOpen || appState.hasThread { appState.leaveThread() }
        let paths = context?.attachments ?? []
        let files = Self.copies(of: paths)
        appState.setAskContext(context, attachments: files)
        if files.count < paths.count {
            appState.showToast(appState.copy.composer.notAttached, kind: .error)
        }
        takeKeyboard(isQuick: true)
    }

    // MARK: The key

    /// What becomes of a hold of the key, as `VoiceController` sees it.
    func show(_ moment: VoiceController.Moment) {
        switch moment {
        case .held:
            guard panel != nil else { return }
            if !scene.isOpen { comeUp() }
            scene.listen()
        case .tapped: if scene.isOpen { close() } else { open() }
        case .spoken: takeKeyboard(isQuick: false)
        case .sent: scene.forgetWords()
        case .handedOver: if scene.isOpen { scene.forgetWords() } else { leave() }
        case .thrownAway: if scene.isOpen { scene.forgetWords() } else { leave(sulks: true) }
        case .failed(let word):
            guard !scene.isOpen else {
                scene.forgetWords()
                return appState.showToast(word, kind: .warning)
            }
            let round = round
            Task {
                await scene.say(word)
                if round == self.round, !scene.isOpen { leave() }
            }
        }
    }

    /// The words of a hold are in the field.
    func settle() async { await scene.settle() }

    /// The window is there, for the drop. It takes no click and no key.
    private func comeUp() {
        guard let panel else { return }
        round += 1
        // That of the one before, if it is still on its way out.
        if appState.hasThread { appState.leaveThread() }
        if let screen = Self.screen() {
            let frame = NSRect(
                x: screen.frame.minX, y: screen.visibleFrame.minY, width: screen.frame.width,
                height: screen.frame.maxY - screen.visibleFrame.minY
            )
            panel.setFrame(frame, display: false)
            let face = menuBar.place(on: screen)
            (scene.roof, scene.icon) = (screen.frame.maxY - screen.visibleFrame.maxY, CGPoint(x: face.x - frame.minX, y: frame.maxY - face.y))
        }
        menuBar.hasFace = false
        panel.takesInput = false
        panel.isAboveMenuBar = true
        panel.orderFrontRegardless()
    }

    private func takeKeyboard(isQuick: Bool) {
        guard let panel else { return }
        if !scene.isOpen {
            if !panel.isVisible { comeUp() }
            round += 1
            (openedAt, tookFocusBack) = (.now, false)
            let round = round
            Task {
                // The last of the drop is in the menu bar until then.
                try? await Task.sleep(for: .seconds(ComposerStage.lands))
                if round == self.round { panel.isAboveMenuBar = false }
            }
        }
        scene.open(isQuick: isQuick)
        panel.takesInput = true
        panel.makeKeyAndOrderFront(nil)
        appState.triggerComposerFocus()
    }

    /// Counts up with everything that happens to the window, so that what is late does nothing.
    private var round = 0

    private func leave(hasAnswer: Bool = false, sulks: Bool = false) {
        round += 1
        let round = round, panel = panel, wasOpen = scene.isOpen
        let seconds = scene.close(hasAnswer: hasAnswer, sulks: sulks)
        if let panel {
            panel.takesInput = false
            panel.isAboveMenuBar = true
            if panel.isKeyWindow {
                // What is typed from now on is for the app below. A window gives up the keyboard only when it goes.
                panel.orderOut(nil)
                panel.orderFrontRegardless()
            }
        }
        Task {
            try? await Task.sleep(for: .seconds(seconds))
            guard round == self.round else { return }
            panel?.orderOut(nil)
            menuBar.hasFace = true
            if wasOpen { appState.leaveThread() }
        }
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
        guard scene.isOpen else { return }
        // A hold that began here ends here.
        appState.voice?.cancelled()
        leave(hasAnswer: appState.hasThread)
    }

    private static func screen() -> NSScreen? {
        let pointer = NSEvent.mouseLocation
        return NSScreen.screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main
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
        // In the empty field, where the button offers to dictate.
        panel.holdsSpace = { [weak self] in
            guard let self, let panel = self.panel else { return false }
            return scene.isOpen && panel.firstResponder is NSText && appState.canListen && appState.voice?.hold.isHeld == false
        }
        panel.onSpace = { [weak self] isDown in
            if isDown { self?.appState.voice?.pressed(isSpace: true) } else { self?.appState.voice?.released() }
        }
        let host = NSHostingView(rootView: PromptView(appState: appState, scene: scene))
        host.sizingOptions = []
        panel.contentView = host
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
        guard let panel, scene.isOpen, !Self.hasFocus(panel) else { return }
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
    /// Whether Space is the key to speak now, and that it went down or up.
    var holdsSpace: () -> Bool = { false }
    var onSpace: (_ isDown: Bool) -> Void = { _ in }
    private var isHoldingSpace = false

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
        animationBehavior = .none
        isReleasedWhenClosed = false
        self.title = title
    }

    /// Without it clicks go through all of it, and with it still where it is clear.
    var takesInput = true {
        didSet {
            ignoresMouseEvents = !takesInput
            if takesInput { ClickThrough.restore(self) }
        }
    }

    var isAboveMenuBar = false {
        didSet { level = isAboveMenuBar ? .init(rawValue: NSWindow.Level.statusBar.rawValue + 1) : .floating }
    }

    override var canBecomeKey: Bool { takesInput }

    override func resignKey() {
        super.resignKey()
        // Somebody else sees it go up.
        isHoldingSpace = false
    }

    /// Escape closes it from wherever the focus is, unless it ends a composed character.
    override func sendEvent(_ event: NSEvent) {
        let isComposing = (firstResponder as? NSTextInputClient)?.hasMarkedText() == true
        if event.type == .keyUp, event.keyCode == 49, isHoldingSpace {
            isHoldingSpace = false
            return onSpace(false)
        }
        guard event.type == .keyDown, !isComposing else {
            super.sendEvent(event)
            return
        }
        if event.keyCode == 49 {
            // The keyboard repeats a key that is held.
            if isHoldingSpace { return }
            if event.modifierFlags.isDisjoint(with: [.command, .control, .option, .shift]), holdsSpace() {
                isHoldingSpace = true
                return onSpace(true)
            }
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

/// Clicks go through the clear parts of a window only until somebody has said whether it ignores them: from then
/// on it is all or nothing. AppKit has no way back, so this takes that mark off again.
enum ClickThrough {
    private typealias Connection = @convention(c) () -> Int32
    private typealias Tags = @convention(c) (Int32, UInt32, UnsafeMutablePointer<UInt64>, Int32) -> Int32

    private static let takesAll: UInt64 = 0x400
    private nonisolated(unsafe) static let server = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_LAZY)
    private static let connection = dlsym(server, "SLSMainConnectionID").map { unsafeBitCast($0, to: Connection.self) }

    @MainActor
    static func restore(_ window: NSWindow) { _ = call("SLSClearWindowTags", window, takesAll) }

    /// For a test: whether clear parts let clicks through.
    @MainActor
    static func isOn(_ window: NSWindow) -> Bool? { call("SLSGetWindowTags", window, 0).map { $0 & takesAll == 0 } }

    @MainActor
    private static func call(_ name: String, _ window: NSWindow, _ tags: UInt64) -> UInt64? {
        guard let connection, let symbol = dlsym(server, name), let number = UInt32(exactly: window.windowNumber) else { return nil }
        var tags = tags
        return unsafeBitCast(symbol, to: Tags.self)(connection(), number, &tags, 64) == 0 ? tags : nil
    }
}
