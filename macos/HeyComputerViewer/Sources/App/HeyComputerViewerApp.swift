import AppKit
import Darwin
import Foundation
import SwiftUI
import ViewerShared
import ViewerVoice

@main
struct HeyComputerViewerApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate

    var body: some Scene {
        Settings {
            EmptyView()
        }
    }
}

// MARK: - POSIX AF_UNIX Control Socket Server (NDJSON)

final class ControlSocketServer: @unchecked Sendable {
    typealias RequestHandler = @Sendable (ControlRequest) async -> ControlReply

    private let queue = DispatchQueue(
        label: "io.github.m4r1vs.hey-computer-viewer.control",
        qos: .userInteractive
    )
    private let handler: RequestHandler
    private var socketPath: String?
    private var serverSource: DispatchSourceRead?
    private var serverFd: Int32 = -1
    private var clients: [Int32: ClientConnection] = [:]

    private final class ClientConnection {
        let fd: Int32
        var source: DispatchSourceRead?
        var buffer = Data()
        var handled = false

        init(fd: Int32) {
            self.fd = fd
        }
    }

    init(handler: @escaping RequestHandler) {
        self.handler = handler
    }

    func start() {
        queue.async { [weak self] in
            self?.bindAndListen()
        }
    }

    func stop() {
        queue.sync {
            if let source = serverSource {
                serverSource = nil
                serverFd = -1
                source.cancel()
            } else if serverFd >= 0 {
                close(serverFd)
                serverFd = -1
            }

            let activeClients = Array(clients.values)
            clients.removeAll()
            for client in activeClients {
                if let src = client.source {
                    client.source = nil
                    src.cancel()
                } else {
                    close(client.fd)
                }
            }

            if let path = socketPath {
                unlinkIfSafe(path: path)
                socketPath = nil
            }
        }
    }

    private func unlinkIfSafe(path: String) {
        var st = stat()
        guard lstat(path, &st) == 0 else { return }
        let fileType = st.st_mode & S_IFMT
        // Only unlink an actual Unix domain socket owned by this user; refuse symlinks, regular files, and dirs.
        guard fileType == S_IFSOCK, st.st_uid == geteuid() else { return }
        unlink(path)
    }

    private func bindAndListen() {
        let path: String
        do {
            path = try ControlProtocol.socketPath(createParentIfNeeded: true)
        } catch {
            NSLog("HeyComputerViewer: failed to resolve control socket path: %@", error.localizedDescription)
            return
        }

        // Refuse to unlink/replace anything other than a stale Unix domain socket owned by this user.
        var existingStat = stat()
        if lstat(path, &existingStat) == 0 {
            let fileType = existingStat.st_mode & S_IFMT
            guard fileType == S_IFSOCK, existingStat.st_uid == geteuid() else {
                NSLog("HeyComputerViewer: refusing unsafe existing control socket at %@", path)
                return
            }
            unlink(path)
        }

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else {
            NSLog("HeyComputerViewer: failed to create AF_UNIX socket (errno %d)", errno)
            return
        }

        var noSigPipe: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))

        let flags = fcntl(fd, F_GETFL, 0)
        _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK)

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = path.utf8CString
        guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
            NSLog("HeyComputerViewer: control socket path too long: %@", path)
            close(fd)
            return
        }

        withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
            let raw = UnsafeMutableRawPointer(ptr).assumingMemoryBound(to: CChar.self)
            for (i, byte) in pathBytes.enumerated() {
                raw[i] = byte
            }
        }

        let addrLen = socklen_t(MemoryLayout<sockaddr_un>.size)
        let bindRes = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                bind(fd, sa, addrLen)
            }
        }
        guard bindRes == 0 else {
            NSLog("HeyComputerViewer: bind(%@) failed (errno %d)", path, errno)
            close(fd)
            return
        }

        guard chmod(path, 0o600) == 0 else {
            NSLog("HeyComputerViewer: chmod(0600, %@) failed (errno %d); failing closed", path, errno)
            close(fd)
            unlinkIfSafe(path: path)
            return
        }

        guard listen(fd, SOMAXCONN) == 0 else {
            NSLog("HeyComputerViewer: listen(%@) failed (errno %d)", path, errno)
            close(fd)
            unlinkIfSafe(path: path)
            return
        }

        self.socketPath = path
        self.serverFd = fd

        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
        source.setEventHandler { [weak self] in
            self?.acceptPendingConnections()
        }
        source.setCancelHandler {
            close(fd)
        }
        self.serverSource = source
        source.resume()
    }

    private func acceptPendingConnections() {
        guard serverFd >= 0 else { return }
        while true {
            let clientFd = accept(serverFd, nil, nil)
            if clientFd < 0 {
                break
            }

            var noSigPipe: Int32 = 1
            _ = setsockopt(clientFd, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe, socklen_t(MemoryLayout<Int32>.size))

            let flags = fcntl(clientFd, F_GETFL, 0)
            _ = fcntl(clientFd, F_SETFL, flags | O_NONBLOCK)

            let client = ClientConnection(fd: clientFd)
            let source = DispatchSource.makeReadSource(fileDescriptor: clientFd, queue: queue)
            source.setEventHandler { [weak self, weak client] in
                guard let self, let client else { return }
                self.readFromClient(client)
            }
            source.setCancelHandler {
                close(clientFd)
            }
            client.source = source
            clients[clientFd] = client
            source.resume()
        }
    }

    private func readFromClient(_ client: ClientConnection) {
        guard !client.handled else { return }
        var temp = [UInt8](repeating: 0, count: 4096)
        while true {
            let n = read(client.fd, &temp, temp.count)
            if n > 0 {
                client.buffer.append(contentsOf: temp[0..<n])
                if let nlIdx = client.buffer.firstIndex(of: 0x0A) {
                    let line = Data(client.buffer[client.buffer.startIndex..<nlIdx])
                    client.handled = true
                    dispatchRequestLine(line, clientFd: client.fd)
                    return
                }
                if client.buffer.count > ControlProtocol.maxRequestLineBytes {
                    client.handled = true
                    replyAndClose(
                        clientFd: client.fd,
                        reply: .failure("Control frame exceeds \(ControlProtocol.maxRequestLineBytes) bytes")
                    )
                    return
                }
            } else if n == 0 {
                client.handled = true
                if !client.buffer.isEmpty {
                    dispatchRequestLine(client.buffer, clientFd: client.fd)
                } else {
                    closeClient(fd: client.fd)
                }
                return
            } else if errno == EAGAIN || errno == EWOULDBLOCK {
                return
            } else if errno == EINTR {
                continue
            } else {
                client.handled = true
                closeClient(fd: client.fd)
                return
            }
        }
    }

    private func dispatchRequestLine(_ lineData: Data, clientFd: Int32) {
        let request: ControlRequest
        do {
            request = try ControlProtocol.decodeRequest(from: lineData)
        } catch {
            replyAndClose(
                clientFd: clientFd,
                reply: .failure("Invalid control JSON: \(error.localizedDescription)")
            )
            return
        }

        let handler = self.handler
        Task { [weak self] in
            let reply = await handler(request)
            self?.queue.async { [weak self] in
                self?.replyAndClose(clientFd: clientFd, reply: reply)
            }
        }
    }

    private func replyAndClose(clientFd: Int32, reply: ControlReply) {
        guard clients[clientFd] != nil else { return }
        if let encoded = try? ControlProtocol.encodeLine(reply) {
            encoded.withUnsafeBytes { rawBuffer in
                guard let base = rawBuffer.baseAddress else { return }
                var sent = 0
                let total = rawBuffer.count
                while sent < total {
                    let n = write(clientFd, base.advanced(by: sent), total - sent)
                    if n > 0 {
                        sent += n
                    } else if n < 0 && errno == EINTR {
                        continue
                    } else {
                        break
                    }
                }
            }
        }
        closeClient(fd: clientFd)
    }

    private func closeClient(fd: Int32) {
        guard let client = clients.removeValue(forKey: fd) else { return }
        if let src = client.source {
            client.source = nil
            src.cancel()
        } else {
            close(fd)
        }
    }
}

// MARK: - AppDelegate (Lifecycle, Main Menu, URL Scheme & Main Window)

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private static let appName = SharedCopy.shared.brand.app
    private static let defaultContentSize = NSSize(width: 1120, height: 820)
    private static let frameAutosaveName = "HeyComputerViewerMainWindow"

    private let appState = AppState()
    private var controlServer: ControlSocketServer?
    private var mainWindow: NSWindow?
    private lazy var menuBar = MenuBarItem(appState: appState) { [weak self] request in
        Task { await self?.open(request) }
    }
    private lazy var prompt = PromptController(notifications: appState.notifications, menuBar: menuBar) { [weak self] request in
        Task { await self?.appState.handleOpenRequest(request) }
    }
    private lazy var switcher = SwitcherController(appState: appState) { [weak self] request in
        Task { await self?.appState.handleOpenRequest(request) }
    }

    private let permissions = VoicePermissions()
    private lazy var voice = VoiceController(window: appState, prompt: prompt.appState, surroundings: .init(
        places: { [weak self] in (self?.promptPlace, self?.windowPlace) },
        show: { [weak self] in self?.prompt.show($0) },
        settle: { [weak self] in await self?.prompt.settle() },
        hasKeyboard: { NSApp.keyWindow != nil },
        explain: { [weak self] kind, notNow in
            guard let self else { return }
            permissions.explain(kind, copy: appState.copy, accent: appState.themeManager.accent, notNow: notNow)
        }
    ))

    func applicationDidFinishLaunching(_ notification: Notification) {
        signal(SIGPIPE, SIG_IGN)
        let launchRequest = parseLaunchArguments()
        let startInBackground = launchRequest.ask || launchRequest.switcher
            || launchRequest.background && !launchRequest.hasExplicitDestination

        // Keep Dock clean while resident in background; switch to `.regular` when launching
        // interactively (or on first window open) so macOS & yabai attach AXStandardWindow.
        NSApp.setActivationPolicy(startInBackground ? .accessory : .regular)

        installMainMenu()

        // Register `hey-computer://` custom URL AppleEvent handler.
        NSAppleEventManager.shared().setEventHandler(
            self,
            andSelector: #selector(handleGetURLEvent(_:withReplyEvent:)),
            forEventClass: AEEventClass(kInternetEventClass),
            andEventID: AEEventID(kAEGetURL)
        )

        wireCallbacks()
        appState.notifications.configure()
        appState.themeManager.startObservingSystemAppearance()

        let server = ControlSocketServer { [weak self] request in
            guard let self else {
                return .failure("Hey Computer is shutting down")
            }
            return await self.handleControlRequest(request)
        }
        self.controlServer = server
        server.start()

        _ = menuBar
        appState.startStatusPolling()
        dispatchLaunchRequest(launchRequest, startInBackground: startInBackground)
        voice.start()
    }

    private var promptPlace: Destination.Place? {
        guard prompt.isOpen else { return nil }
        return place(prompt.appState, hasFocus: prompt.hasFocus)
    }

    /// Nothing of a window that is behind others, or on another space.
    private var windowPlace: Destination.Place? {
        guard let window = mainWindow, window.isVisible, window.occlusionState.contains(.visible) else { return nil }
        return place(appState, hasFocus: window.isKeyWindow)
    }

    private func place(_ state: AppState, hasFocus: Bool) -> Destination.Place {
        .init(
            question: state.conversation.openQuestion?.conversation, turn: state.hasThread ? state.lastTurnId : nil,
            hasFocus: hasFocus
        )
    }

    func applicationWillTerminate(_ notification: Notification) {
        controlServer?.stop()
        controlServer = nil
        voice.stop()
        appState.themeManager.stopObserving()
        Task {
            await appState.shutdown()
            await prompt.appState.shutdown()
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            showAndFocusWindow()
        }
        return true
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls {
            handleIncomingURL(url)
        }
    }

    @objc private func handleGetURLEvent(
        _ event: NSAppleEventDescriptor,
        withReplyEvent replyEvent: NSAppleEventDescriptor
    ) {
        guard let rawURL = event.paramDescriptor(forKeyword: AEKeyword(keyDirectObject))?.stringValue,
              let url = URL(string: rawURL)
        else {
            return
        }
        handleIncomingURL(url)
    }

    private func handleIncomingURL(_ url: URL) {
        guard let openReq = OpenRequest.from(url: url) else { return }
        Task { await appState.handleOpenRequest(openReq) }
    }

    /// Of a program: the prompt or the switcher over what is there, or the window.
    private func open(_ request: OpenRequest) async {
        if request.ask {
            await prompt.prepare(request)
            prompt.open(request.askContext)
        } else if request.switcher {
            // Without the window, but with what it starts.
            await appState.handleOpenRequest(OpenRequest(
                background: true, config: request.config, socket: request.socket, stateDir: request.stateDir
            ))
            switcher.toggle()
        } else {
            await appState.handleOpenRequest(request)
        }
    }

    /// Install a minimal standard macOS menu bar (Application, Edit, View, Window) so
    /// native `⌘C`/`⌘V`/`⌘X`/`⌘A`/`⌘Z`/`⌘W`/`⌘M` responder actions work cleanly
    /// in SwiftUI text editors, `NSTextView`, and `WKWebView`.
    private func installMainMenu() {
        let mainMenu = NSMenu()

        // Application menu
        let appMenuItem = NSMenuItem()
        let appMenu = NSMenu(title: Self.appName)
        appMenu.addItem(
            withTitle: "Hide \(Self.appName)",
            action: #selector(NSApplication.hide(_:)),
            keyEquivalent: "h"
        )
        let hideOthersItem = appMenu.addItem(
            withTitle: "Hide Others",
            action: #selector(NSApplication.hideOtherApplications(_:)),
            keyEquivalent: "h"
        )
        hideOthersItem.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(
            withTitle: "Show All",
            action: #selector(NSApplication.unhideAllApplications(_:)),
            keyEquivalent: ""
        )
        appMenu.addItem(.separator())
        appMenu.addItem(
            withTitle: "Quit \(Self.appName)",
            action: #selector(NSApplication.terminate(_:)),
            keyEquivalent: "q"
        )
        appMenuItem.submenu = appMenu
        mainMenu.addItem(appMenuItem)

        // Edit menu
        let editMenuItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(
            withTitle: "Undo",
            action: Selector(("undo:")),
            keyEquivalent: "z"
        )
        let redoItem = editMenu.addItem(
            withTitle: "Redo",
            action: Selector(("redo:")),
            keyEquivalent: "z"
        )
        redoItem.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(.separator())
        editMenu.addItem(
            withTitle: "Cut",
            action: #selector(NSText.cut(_:)),
            keyEquivalent: "x"
        )
        editMenu.addItem(
            withTitle: "Copy",
            action: #selector(NSText.copy(_:)),
            keyEquivalent: "c"
        )
        editMenu.addItem(
            withTitle: "Paste",
            action: #selector(NSText.paste(_:)),
            keyEquivalent: "v"
        )
        editMenu.addItem(
            withTitle: "Select All",
            action: #selector(NSText.selectAll(_:)),
            keyEquivalent: "a"
        )
        editMenuItem.submenu = editMenu
        mainMenu.addItem(editMenuItem)

        // Window menu
        let windowMenuItem = NSMenuItem()
        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(
            withTitle: "Close",
            action: #selector(NSWindow.performClose(_:)),
            keyEquivalent: "w"
        )
        windowMenu.addItem(
            withTitle: "Minimize",
            action: #selector(NSWindow.performMiniaturize(_:)),
            keyEquivalent: "m"
        )
        windowMenu.addItem(
            withTitle: "Zoom",
            action: #selector(NSWindow.performZoom(_:)),
            keyEquivalent: ""
        )
        windowMenu.addItem(.separator())
        windowMenu.addItem(
            withTitle: "Bring All to Front",
            action: #selector(NSApplication.arrangeInFront(_:)),
            keyEquivalent: ""
        )
        windowMenuItem.submenu = windowMenu
        mainMenu.addItem(windowMenuItem)

        NSApp.mainMenu = mainMenu
        NSApp.windowsMenu = windowMenu
    }

    private func wireCallbacks() {
        appState.onWindowCommand = { [weak self] command in
            guard let self else { return }
            switch command {
            case .showAndFocus:
                self.showAndFocusWindow()
            case .hide:
                self.hideWindow()
            case .toggle:
                self.toggleWindow()
            case .setTitle(let title):
                self.mainWindow?.title = title
            }
        }

        appState.isInFront = { [weak self] in self?.mainWindow?.isKeyWindow == true }

        appState.notifications.onOpenTurn = { [weak self] turnId, conversationId, focusComposer in
            guard let self else { return }
            Task {
                var req = OpenRequest()
                req.turnId = turnId ?? conversationId
                req.focusComposer = focusComposer
                await self.appState.handleOpenRequest(req)
            }
        }

        appState.notifications.onReply = { [weak self] conversationId, turnId, text, isQuestion in
            guard let self else { return }
            Task {
                if !self.appState.isBooted {
                    await self.appState.boot()
                }
                if isQuestion, let convId = conversationId ?? turnId {
                    await self.appState.answerQuestion(conversationId: convId, answer: text)
                } else if let turn = turnId ?? conversationId {
                    await self.appState.sendPromptText(text, to: .turn(turn))
                } else {
                    // Only the prompt begins a conversation.
                    await self.open(OpenRequest(ask: true))
                    self.prompt.appState.composerText = text
                }
            }
        }
    }

    private func parseLaunchArguments() -> OpenRequest {
        let rawArgs = Array(CommandLine.arguments.dropFirst())
        switch ViewerCLIArgs.parse(rawArgs) {
        case .success(let req):
            return req
        case .failure:
            return OpenRequest()
        }
    }

    private func dispatchLaunchRequest(_ parsed: OpenRequest, startInBackground: Bool) {
        Task {
            // Ahead of the first use, which should not have to wait.
            await prompt.prepare(parsed)
            if parsed.ask { prompt.open(parsed.askContext) }
        }
        if startInBackground {
            Task {
                if parsed.config != nil || parsed.socket != nil || parsed.stateDir != nil {
                    await appState.bridge.reconfigure(
                        configPath: parsed.config,
                        socketPath: parsed.socket,
                        stateDir: parsed.stateDir
                    )
                }
                await appState.boot()
                if parsed.switcher { switcher.open() }
            }
        } else {
            Task {
                await appState.handleOpenRequest(parsed)
            }
        }
    }

    private func handleControlRequest(_ request: ControlRequest) async -> ControlReply {
        switch request {
        case .ping:
            return .success

        case .open(let openReq):
            await open(openReq)
            return .success

        case .presentNotification(let req):
            voice.answers.take(req)
            if let problem = await appState.notifications.present(req) {
                return .failure(problem)
            }
            return .success

        case .dismissNotification(let req):
            await appState.notifications.dismiss(req)
            return .success
        }
    }

    // MARK: - Single Resident Main Window (AXStandardWindow)

    private func ensureMainWindow() -> NSWindow {
        if let existing = mainWindow {
            return existing
        }

        let window = Self.makeWindow(appState)
        window.delegate = self

        window.setFrameAutosaveName(Self.frameAutosaveName)
        if !window.setFrameUsingName(Self.frameAutosaveName)
            || window.frame.width < window.minSize.width
            || window.frame.height < window.minSize.height
        {
            window.setContentSize(Self.defaultContentSize)
            window.center()
        }

        mainWindow = window
        return window
    }

    static func makeWindow(_ appState: AppState) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: defaultContentSize),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        // For the list of windows. In the window itself the title is a button.
        window.title = appState.windowTitle
        window.titleVisibility = .hidden
        window.minSize = NSSize(width: 760, height: 520)
        window.titlebarAppearsTransparent = true
        // It has nothing in it, and makes the title bar as high as the buttons beside it.
        window.toolbar = NSToolbar()
        window.toolbarStyle = .unified
        window.titlebarSeparatorStyle = .none
        window.isMovableByWindowBackground = false
        window.isReleasedWhenClosed = false
        let hostingController = NSHostingController(rootView: WindowView(appState: appState))
        hostingController.sizingOptions = []
        window.contentViewController = hostingController
        window.setContentSize(defaultContentSize)
        return window
    }

    private func showAndFocusWindow() {
        // Ensure regular activation policy so macOS & yabai attach an AXUIElement
        // with subrole `AXStandardWindow` and retain tracking across scratchpad toggles.
        if NSApp.activationPolicy() != .regular {
            NSApp.setActivationPolicy(.regular)
        }

        let isNew = mainWindow == nil, window = ensureMainWindow()

        NSApp.unhide(nil)
        _ = NSRunningApplication.current.activate(options: [.activateAllWindows])
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
        window.orderFrontRegardless()
        // A new one gives the focus to the first view that can have it.
        if isNew, appState.conversation.view.focusedCard != nil { window.makeFirstResponder(nil) }
        appState.setWindowVisible(true)
    }

    private func hideWindow() {
        voice.cancelDictation(into: appState)
        mainWindow?.orderOut(nil)
        appState.setWindowVisible(false)
    }

    private func toggleWindow() {
        if let window = mainWindow, window.isVisible && (window.isKeyWindow || NSApp.isActive) {
            hideWindow()
        } else {
            showAndFocusWindow()
        }
    }

    // MARK: - NSWindowDelegate

    func windowDidBecomeKey(_ notification: Notification) { appState.noteSeen() }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        // Hide instead of quitting so resident scratchpad toggle stays instant.
        hideWindow()
        return false
    }
}
