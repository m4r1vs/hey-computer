import AppKit
import Foundation
import Observation
import Security
import UniformTypeIdentifiers
import SwiftUI
import ViewerConversation
import ViewerShared

// MARK: - Navigation & UI Models

/// What is on the screen of the window or the prompt: where a message goes, and which events are about it.
/// Another page is another value, so that nothing of the one before is left.
struct Page {
    enum Content {
        /// The window has the list of all conversations then. What is asked in the prompt begins one.
        case nothing
        /// Its thread is not known before it has been loaded.
        case thread(ViewerThread?)
        case document(StandaloneMarkdownDocument)
    }

    /// Tells what was asked for on another page that it comes too late.
    let number: Int
    var content = Content.nothing
    var conversation: UInt64?
    /// The one that it was opened with, or that has begun or ended last.
    var turn: UInt64?
    /// Writes the last of the turns that run.
    var stream: String?
}

public enum WindowCommand: Equatable, Sendable {
    case showAndFocus
    case hide
    case toggle
    case setTitle(String)
}

public struct StandaloneMarkdownDocument: Equatable, Sendable {
    public var title: String
    public var filePath: String
    public var html: String
    public var markdown: String

    public init(title: String, filePath: String, html: String, markdown: String = "") {
        self.title = title
        self.filePath = filePath
        self.html = html
        self.markdown = markdown
    }
}

public struct ComposerAttachment: Identifiable, Equatable, Sendable {
    public let id: UUID
    public var path: String
    public var displayName: String
    public var mimeType: String?
    public var byteSize: Int64?

    public init(
        id: UUID = UUID(),
        path: String,
        displayName: String? = nil,
        mimeType: String? = nil,
        byteSize: Int64? = nil
    ) {
        self.id = id
        self.path = path
        self.displayName = displayName ?? URL(fileURLWithPath: path).lastPathComponent
        self.mimeType = mimeType
        self.byteSize = byteSize
    }

    /// Nil unless it is a file that exists.
    init?(fileURL url: URL) {
        guard url.isFileURL else { return nil }
        let path = url.standardizedFileURL.path
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: path, isDirectory: &isDir), !isDir.boolValue else {
            return nil
        }
        let attrs = try? FileManager.default.attributesOfItem(atPath: path)
        self.init(
            path: path,
            mimeType: UTType(filenameExtension: url.pathExtension.lowercased())?.preferredMIMEType,
            byteSize: (attrs?[.size] as? NSNumber)?.int64Value
        )
    }
}

public struct SnippetConfirmState: Identifiable, Equatable, Sendable {
    public let id: UUID
    public var code: String
    public var lang: String
    public var preview: String
    public var codeIndex: Int?
    public var turnId: UInt64?
    public var blockId: String?

    public init(
        id: UUID = UUID(),
        code: String,
        lang: String,
        preview: String,
        codeIndex: Int? = nil,
        turnId: UInt64? = nil,
        blockId: String? = nil
    ) {
        self.id = id
        self.code = code
        self.lang = lang
        self.preview = preview
        self.codeIndex = codeIndex
        self.turnId = turnId
        self.blockId = blockId
    }
}

/// A message of the app in its own windows, for when macOS may not show it.
public struct ToastItem: Identifiable, Equatable, Sendable {
    public enum Kind: String, Equatable, Sendable {
        case info
        case success
        case warning
        case error
    }

    public let id: UUID
    public var kind: Kind
    public var message: String
    /// The file that it is about.
    public var path: String?

    public init(id: UUID = UUID(), kind: Kind = .info, message: String, path: String? = nil) {
        self.id = id
        self.kind = kind
        self.message = message
        self.path = path
    }
}

public struct BootFlags: Equatable, Sendable {
    public var remarkableAvailable: Bool
    public var remarkableDir: String
    public var assetsDir: String?
    public var dropCap: Bool
    public var showTurnInfo: Bool
    public var vaultDir: String?
    public var stateDir: String?

    public init(
        remarkableAvailable: Bool = false,
        remarkableDir: String = "/Reading/Morning Brief",
        assetsDir: String? = nil,
        dropCap: Bool = false,
        showTurnInfo: Bool = false,
        vaultDir: String? = nil,
        stateDir: String? = nil
    ) {
        self.remarkableAvailable = remarkableAvailable
        self.remarkableDir = remarkableDir
        self.assetsDir = assetsDir
        self.dropCap = dropCap
        self.showTurnInfo = showTurnInfo
        self.vaultDir = vaultDir
        self.stateDir = stateDir
    }
}

// MARK: - AppState

@MainActor
@Observable
public final class AppState {
    // Core services
    public let bridge: BridgeClient
    public let themeManager: ThemeManager
    public let notifications: NotificationService
    public var copy: SharedCopy = .fallback

    /// Whether it belongs to the floating prompt instead of the window.
    public let isPrompt: Bool
    /// What the prompt leaves to the window.
    public var onOpenInWindow: ((OpenRequest) -> Void)?
    /// Height of the whole page, which the prompt grows with.
    public private(set) var pageHeight: Double = 0
    /// Everything that depends on what is shown is part of it, or follows from it. Only `show` puts another
    /// one here.
    private(set) var page = Page(number: 0) { didSet { noteStreaming() } }
    /// The next page while it is loaded. The one before stays until it is there, or if it cannot be.
    private struct Opening {
        let number: Int
        /// Nil for a document.
        var turn: UInt64?
        let task: Task<Void, Never>
    }
    private var opening: Opening?
    private var lastPageNumber = 0
    /// Messages go out one after the other. Each waits until the daemon has the one before: the bridge
    /// may be quicker with a short one than with the files of the one before.
    @ObservationIgnored private var lastMessage: Task<Void, Never>?
    @ObservationIgnored private var lastArrival: Task<Void, Never>?
    /// Stop is for all that was sent before it.
    @ObservationIgnored private var stops = 0
    /// A stream of this process of the bridge. It still says when its turn has ended after its page was left.
    private struct Stream {
        /// Where it was asked for. Nil for one that no page wants.
        var page: Int?
        /// The daemon has its request, or never will. Before that, the bridge would drop it with the stream.
        var isSettled = false
        /// Nothing more comes on it.
        var hasEnded = false
        /// Stop was pressed before that.
        var isStopped = false
        /// What goes back into the composer if the daemon does not take it.
        var draft: Draft?
        /// Ends when it is settled, or after a while.
        var arrival: Task<Void, Never>?
    }
    /// The one of the ask that the bridge has not named yet.
    private var asking: Stream? { didSet { noteStreaming() } }
    private var streams: [String: Stream] = [:]
    /// The numbers of streams are those of this process of the bridge.
    private var bridgeNumber: UInt64 = 0

    // Navigation & primary view state
    public var selectedTurnId: UInt64? { opening?.turn ?? page.turn }
    public var activeThread: ViewerThread? { if case .thread(let thread) = page.content { thread } else { nil } }
    public var standaloneMarkdown: StandaloneMarkdownDocument? {
        if case .document(let document) = page.content { document } else { nil }
    }
    public var historyFeed: ViewerHistoryFeed = ViewerHistoryFeed()
    /// When its running turns were at the seconds that it has.
    private(set) var historyTime = Date.now
    /// Nothing is open, or about to be.
    var showsList: Bool { if case .nothing = page.content { true } else { false } }
    /// For the page of all conversations.
    @ObservationIgnored private(set) lazy var library = ConversationPicker(appState: self, startsAtFirst: false) { [weak self] in self?.openConversation($0) }
    /// For the switcher of the window. The one that opens alone has its own.
    @ObservationIgnored private(set) lazy var switcher = ConversationPicker(appState: self, limit: 9) { [weak self] in self?.openConversation($0) }
    /// Whether a person has its page before them, and not only open. Set by the owner of the window.
    @ObservationIgnored var isInFront: () -> Bool = { false }
    /// Speaking to Computer, for both pages the same. Nil where nobody listens.
    weak var voice: VoiceController?
    /// Every event, also those of pages that were left.
    @ObservationIgnored var onBridgeEvent: (BridgeEvent) -> Void = { _ in }
    /// The switcher is open in the window.
    public var switcherVisible: Bool = false
    public var status: BridgeStatus = BridgeStatus()
    public var windowTitle: String = SharedCopy.fallback.list.all
    public var isLoading: Bool { opening != nil }
    public var isBooted: Bool = false
    public var isWindowVisible: Bool = false

    // Live streaming state
    public var isStreaming: Bool { page.stream != nil || asking?.page == page.number }
    /// The turn being answered. Unknown until the daemon has accepted the request.
    var runningTurn: UInt64? { conversation.runningTurns.last }
    /// A card was used, and the turn that it starts is not there yet. What the composer sent now would
    /// go before it.
    var isCardStarting = false {
        didSet { noteStreaming() }
    }
    /// See `ConversationState.isAwaitingAnswer`.
    public internal(set) var isAwaitingAnswer: Bool = false
    /// Counts the steps of all turns.
    public private(set) var stepCount: Int = 0
    private var lastStep: String?
    /// An answer is being made. Not so while the turn waits for the user.
    public var isWorking: Bool { isStreaming && !isAwaitingAnswer }
    /// Whether it shows a thread, or is about to.
    public var hasThread: Bool {
        if case .thread = page.content { return true }
        return opening?.turn != nil
    }

    // Composer state
    public var composerText: String = ""
    public var profileThinkingLabels: [String: String] = SharedCopy.fallback.defaultThinkingLabels
    public var attachments: [ComposerAttachment] = []
    public var composerFocusTrigger: Int = 0
    public var composerHint: String?
    /// What the prompt was opened for, until it is sent or left
    public private(set) var askContext: AskContext?

    // Overlay state
    public var onWindowCommand: ((WindowCommand) -> Void)?
    public var snippetConfirmRequest: SnippetConfirmState?
    public var exportSheetVisible: Bool = false
    public var shortcutsSheetVisible: Bool = false
    public var findVisible: Bool = false
    public var findQuery: String = ""
    /// `nil` while nothing is looked for.
    private(set) var hasFindMatch: Bool?
    /// A morning brief has them also where the reader has not switched them on, until they switch them off.
    @ObservationIgnored private var keepsDropCaps = true
    public var toasts: [ToastItem] = []
    public var bootFlags: BootFlags = BootFlags()
    public var lastScrollY: Double = 0

    // Internal background tasks & queues
    private var eventLoopTask: Task<Void, Never>?
    private var statusPollingTask: Task<Void, Never>?
    private var scrollSaveTask: Task<Void, Never>?
    private var bootTask: Task<Void, Never>?
    private var localStreamSeq: UInt64 = 0

    /// The thread or the document of the window, or the thread of the prompt.
    @ObservationIgnored private(set) lazy var conversation = makeConversation()
    public init(
        bridge: BridgeClient = BridgeClient(),
        themeManager: ThemeManager = ThemeManager(),
        notifications: NotificationService = NotificationService(),
        isPrompt: Bool = false
    ) {
        self.isPrompt = isPrompt
        self.bridge = bridge
        self.themeManager = themeManager
        self.notifications = notifications
        let loadedCopy = AssetResolver.sharedCopyData(bootAssetsDir: nil)
            .flatMap { try? SharedCopy(data: $0) } ?? .fallback
        self.copy = loadedCopy
        self.windowTitle = loadedCopy.list.all
        self.profileThinkingLabels = loadedCopy.defaultThinkingLabels

        self.themeManager.onThemeChanged = { [weak self] in self?.syncLook() }
        if isPrompt {
            conversation.view.onContentHeight = { [weak self] in self?.pageHeight = $0 }
            // It grows with the page, and a bar would flash each time.
            conversation.view.hasScroller = false
            conversation.view.sheet = { AnyView(AnswerSheet(surface: $0)) }
            conversation.view.underlap = PromptView.underlap
            conversation.view.sideRoom = SheetShadows.margin
            conversation.view.topRoom = SheetShadows.margin
            conversation.showsWork = false
        } else {
            // Where to go on reading is the window's to remember.
            conversation.view.onScroll = { [weak self] in self?.noteScroll(to: $0) }
        }
        syncLook()
    }

    private func syncLook() {
        conversation.setLook(pageLook, accent: themeManager.accent, needsYou: themeManager.needsYou)
        conversation.thinkingLabels = profileThinkingLabels
        conversation.showsInfo = bootFlags.showTurnInfo
        conversation.keepsDropCaps = keepsDropCaps
    }

    private func noteScroll(to y: CGFloat) {
        lastScrollY = max(0, y)
        scheduleResumeStateSave()
    }

    // MARK: - Boot & Lifecycle

    public func boot() async {
        if let existing = bootTask {
            await existing.value
            return
        }
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            self.startBridgeEventLoopIfNeeded()
            do {
                let payload = try await self.bridge.send(command: "boot", as: BootPayload.self)
                self.applyBootPayload(payload)
                self.isBooted = true
            } catch {
                self.isBooted = false
                self.showToast("\(copy.fail.agentDown): \(error.localizedDescription)", kind: .error)
            }
            await self.refreshStatus()
            await self.loadHistory()
        }
        bootTask = task
        await task.value
        bootTask = nil
    }

    private func applyBootPayload(_ payload: BootPayload) {
        if let copyData = AssetResolver.sharedCopyData(bootAssetsDir: payload.assetsDir),
           let loaded = try? SharedCopy(data: copyData)
        {
            copy = loaded
        }
        if !payload.profileThinkingLabels.isEmpty {
            profileThinkingLabels = payload.profileThinkingLabels
        } else {
            profileThinkingLabels = copy.defaultThinkingLabels
        }
        if let history = payload.history {
            setHistory(history)
        }
        bootFlags = BootFlags(
            remarkableAvailable: payload.remarkableAvailable,
            remarkableDir: payload.remarkableDir.isEmpty ? "/Reading/Morning Brief" : payload.remarkableDir,
            assetsDir: payload.assetsDir,
            dropCap: payload.dropCap,
            showTurnInfo: bootFlags.showTurnInfo,
            vaultDir: payload.vaultDir,
            stateDir: payload.stateDir
        )
        themeManager.applyBootPalette(payload.palette, systemDarkOverride: payload.systemDark)
        syncLook()
    }

    public func setWindowVisible(_ visible: Bool) {
        isWindowVisible = visible
        if visible {
            startStatusPolling()
            Task { await refreshStatus() }
        } else {
            statusPollingTask?.cancel()
            statusPollingTask = nil
        }
    }

    private func startStatusPolling() {
        guard statusPollingTask == nil else { return }
        statusPollingTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                // Nothing says when a conversation was read on another device, or what runs beside the open one.
                let isListed = self?.showsList == true || self?.switcherVisible == true
                try? await Task.sleep(for: .seconds(isListed ? 3 : 10))
                guard !Task.isCancelled, let self, self.isWindowVisible else { break }
                await self.refreshStatus()
                if isListed { await self.loadHistory(quietly: true) }
            }
        }
    }

    public func shutdown() async {
        statusPollingTask?.cancel()
        statusPollingTask = nil
        scrollSaveTask?.cancel()
        scrollSaveTask = nil
        eventLoopTask?.cancel()
        eventLoopTask = nil
        await bridge.stop()
    }

    // MARK: - Open / Deep-Link Request Routing

    public func handleOpenRequest(_ req: OpenRequest) async {
        if req.config != nil || req.socket != nil || req.stateDir != nil {
            await bridge.reconfigure(configPath: req.config, socketPath: req.socket, stateDir: req.stateDir)
            isBooted = false
        }

        if req.toggle && !req.hasExplicitDestination {
            onWindowCommand?(.toggle)
            if !isBooted {
                await boot()
            }
            if req.focusComposer {
                triggerComposerFocus()
            }
            return
        }

        if req.background && !req.hasExplicitDestination {
            if !isBooted {
                await boot()
            }
            return
        }

        if req.dropCap {
            bootFlags.dropCap = true
            syncLook()
        }

        onWindowCommand?(.showAndFocus)
        if !isBooted {
            await boot()
        }

        if let name = req.schedule {
            await openLastRun(ofSchedule: name)
        } else if let turnId = req.turnId {
            await selectTurn(turnId)
            if activeThread == nil, let fallbackFile = req.file, !fallbackFile.isEmpty {
                await openMarkdownFile(fallbackFile)
            }
        } else if let filePath = req.file, !filePath.isEmpty {
            await openMarkdownFile(filePath)
        } else if let recall = req.recall {
            showList(looksFor: recall)
        } else if req.history {
            showList()
        } else if req.resume {
            await resumeLastView()
        }

        if req.focusComposer {
            triggerComposerFocus()
        }
        await refreshStatus()
    }

    /// A schedule has no page here. What it did last is a conversation.
    private func openLastRun(ofSchedule name: String) async {
        let run = try? await bridge.send(command: "schedule_run", fields: ["name": .string(name)])
        if let turn = run?["turnId"]?.uint64Value { await selectTurn(turn) } else { showList(looksFor: name) }
    }

    /// The list, if there is nothing to go on with.
    private func resumeLastView() async {
        guard let boot = try? await bridge.send(command: "boot", fields: ["resume": .bool(true)], as: BootPayload.self) else { return }
        applyBootPayload(boot)
        guard let resume = boot.resumeState else { return }
        if let tid = resume.turnId, tid > 0 {
            await open(tid, at: SavedReading.place(openedBy: tid) ?? (resume.scrollY > 0 ? .y(resume.scrollY) : nil)).task.value
        } else if let file = resume.file, !file.isEmpty {
            let expanded = (file as NSString).expandingTildeInPath
            if FileManager.default.fileExists(atPath: expanded) { await openMarkdownFile(expanded) }
        }
    }

    // MARK: - History & Threads

    /// `quietly` is for what the reader has not asked for.
    public func loadHistory(quietly: Bool = false) async {
        do {
            setHistory(try await conversations(with: ""))
        } catch {
            if quietly { return }
            showToast("\(copy.list.notLoaded): \(error.localizedDescription)", kind: .error)
        }
    }

    /// All, or those with these words in them.
    func conversations(with words: String) async throws -> ViewerHistoryFeed {
        try await bridge.send(
            command: "load_history", fields: ["query": .string(words), "limit": .int(50)], as: ViewerHistoryFeed.self
        )
    }

    private func setHistory(_ feed: ViewerHistoryFeed) {
        historyFeed = feed
        historyTime = .now
    }

    /// From the list, by one of its turns.
    func openConversation(_ turnId: UInt64) {
        switcherVisible = false
        Task { await selectTurn(turnId) }
    }

    /// Whether the thread of this turn is on the screen now. Not so if it cannot be loaded, or if
    /// something else was opened meanwhile.
    @discardableResult
    public func selectTurn(_ turnId: UInt64, scrollY: Double? = nil) async -> Bool {
        let opening = open(turnId, at: scrollY.map { .y($0) })
        await opening.task.value
        return page.number == opening.number
    }

    private func open(_ turnId: UInt64, at place: ConversationView.Place? = nil) -> Opening {
        return open(turn: turnId) { await self.load(turnId, page: $0, place: place ?? .turn(turnId)) }
    }

    /// What `load` gets is the number of the page that it is to show.
    private func open(turn: UInt64? = nil, load: @escaping @MainActor (Int) async -> Void) -> Opening {
        lastPageNumber += 1
        let number = lastPageNumber
        let next = Opening(number: number, turn: turn, task: Task {
            await load(number)
            if self.opening?.number == number { self.opening = nil }
        })
        opening = next
        return next
    }

    /// The only place where the page becomes another one.
    private func show(_ next: Page) {
        opening = nil
        page = next
    }

    private func load(_ turnId: UInt64, page number: Int, place: ConversationView.Place) async {
        do {
            let thread = try await bridge.send(
                command: "load_thread",
                fields: ["turn_id": .uint(turnId)],
                as: ViewerThread.self
            )
            // Something else was opened since.
            guard opening?.number == number else { return }
            // The turn that runs can be of this thread too.
            let before = page.number
            show(Page(
                number: number, content: .thread(thread),
                conversation: thread.primaryConversationId, turn: turnId, stream: page.stream
            ))
            updateWindowTitle(thread.title)

            conversation.receive(.threadLoaded(thread), stream: nil, place: place)
            for (sid, stream) in streams where stream.page == before && conversation.follows(UInt64(sid)) {
                streams[sid]?.page = number
            }

            // The conversation attaches itself, unless it follows the turn already. Without this, the
            // composer would keep acting on the thread that was open before.
            if !conversation.follows(page.stream.flatMap(UInt64.init)) { await detachActiveStream() }
            leaveStreams(of: before)
            noteSeen()
            await notifications.dismiss(DismissNotificationRequest(conversationId: thread.primaryConversationId, turnId: turnId))
        } catch {
            guard opening?.number == number else { return }
            showToast("\(copy.action.notOpened): \(error.localizedDescription)", kind: .error)
        }
    }

    /// The daemon keeps which answers nobody has opened, for all devices. An older one does not, and says so.
    func noteSeen() {
        guard isInFront(), opening == nil, let turn = conversation.newestTurn else { return }
        for index in historyFeed.items.indices where conversation.shows(turn: historyFeed.items[index].turnId) {
            historyFeed.items[index].unseen = false
        }
        Task { _ = try? await bridge.send(command: "turn_seen", fields: ["turn_id": .uint(turn)]) }
    }

    /// For the conversation, which knows when something is missing.
    func reloadThread(at turnId: UInt64) async throws {
        let thread = try await bridge.send(
            command: "load_thread",
            fields: ["turn_id": .uint(turnId)],
            as: ViewerThread.self
        )
        // Then something else is needed by now. Two threads could come in the wrong order.
        try Task.checkCancellation()
        // Something else may have been opened since.
        guard conversation.shows(turn: turnId) else { return }
        page.content = .thread(thread)
        updateWindowTitle(thread.title)
        conversation.receive(.threadLoaded(thread), stream: nil)
    }

    public func openMarkdownFile(_ path: String) async {
        await open { await self.loadMarkdownFile(path, page: $0) }.task.value
    }

    private func loadMarkdownFile(_ path: String, page number: Int) async {
        do {
            let result = try await bridge.send(
                command: "render_markdown_file",
                fields: ["path": .string(path)]
            )
            // Something else was opened since.
            guard opening?.number == number else { return }
            let title = result?["title"]?.stringValue ?? URL(fileURLWithPath: path).lastPathComponent
            let resolvedPath = result?["filePath"]?.stringValue ?? path
            let html = result?["html"]?.stringValue ?? ""
            let markdown = result?["markdown"]?.stringValue ?? ""
            let doc = StandaloneMarkdownDocument(title: title, filePath: resolvedPath, html: html, markdown: markdown)
            show(Page(number: number, content: .document(doc)))
            updateWindowTitle(title)

            conversation.receive(
                .documentLoaded(ConversationDocument(title: title, path: resolvedPath), html: html), stream: nil
            )
        } catch {
            guard opening?.number == number else { return }
            showToast("Failed to open Markdown file: \(error.localizedDescription)", kind: .error)
        }
    }

    /// What runs goes on without it.
    public func closePage() {
        lastPageNumber += 1
        show(Page(number: lastPageNumber))
        updateWindowTitle("")
        conversation.receive(.cleared, stream: nil)
    }

    /// The page of all conversations.
    public func showList(looksFor words: String? = nil) {
        switcherVisible = false
        library.reset()
        if let words { library.query = words }
        if showsList { opening = nil } else {
            leaveStreams(of: page.number)
            closePage()
        }
        Task { await loadHistory() }
    }

    public func triggerComposerFocus(hint: String? = nil) {
        if let hint, !hint.isEmpty {
            composerHint = hint
        }
        composerFocusTrigger += 1
    }

    // MARK: - Prompting, Streaming, Queuing, Questions & Cancellation

    /// The last turn of the thread on screen, or of the one that is about to be, also when it failed or
    /// is still running. A reply to an older turn is a branch that leaves out the later ones. Only what
    /// is shown counts: other turns begin and end as well.
    var lastTurnId: UInt64? { opening?.turn ?? conversation.newestTurn }

    /// Whether a turn is of the conversation on screen, by its number, that of the conversation, or that
    /// of the turn it replies to.
    private func isOnPage(_ ids: UInt64?...) -> Bool {
        let ids = ids.compactMap(\.self)
        let own = (activeThread?.turns.map(\.turnId) ?? [])
            + [activeThread?.primaryConversationId, page.conversation, page.turn]
        return ids.isEmpty || ids.contains { id in own.contains(id) || conversation.shows(turn: id) }
    }

    private func noteStreaming() {
        conversation.isSending = isStreaming || isCardStarting
    }

    /// Where a message goes.
    enum Target {
        /// On with the page of this number.
        case page(Int)
        /// On with the conversation of this turn, at its end.
        case turn(UInt64)
    }

    enum Arrival {
        case there
        /// The page could not be opened, the daemon did not take it, or the reader stopped it.
        case failed
        /// Another page was opened.
        case left
    }

    /// What the composer is for: the page that is shown, or about to be.
    private var composerTarget: Target {
        if lastTurnId == nil, let turn = askContext?.replyTo { return .turn(turn) }
        return .page(opening?.number ?? page.number)
    }

    /// The number of the page that this is about, which opens at once if it is not the one shown.
    func open(_ target: Target) -> Int {
        switch target {
        case .page(let shown):
            return shown
        case .turn(let turn) where opening == nil && conversation.shows(turn: turn):
            return page.number
        case .turn(let turn):
            return (opening.flatMap { $0.turn == turn ? $0 : nil } ?? open(turn)).number
        }
    }

    /// Nothing is sent to, or written for, a conversation that is not on screen.
    func arrive(at number: Int) async -> Arrival {
        if let opening, opening.number == number { await opening.task.value }
        if page.number == number { return .there }
        return lastPageNumber == number ? .failed : .left
    }

    /// In the order in which they were sent.
    private func inOrder(_ draft: Draft, send: @escaping @MainActor () async -> Arrival) async {
        let before = lastMessage
        let stops = stops
        let message = Task {
            await before?.value
            await self.lastArrival?.value
            self.keep(draft, after: stops == self.stops ? await send() : .failed)
        }
        lastMessage = message
        await message.value
    }

    private static func streamId(in data: AnyCodable?) -> String? {
        let id = data?["streamId"] ?? data?["stream_id"]
        return id?.uint64Value.map(String.init) ?? id?.stringValue
    }

    /// What Return does in the composer, and its one button. With `nudge`, Computer leaves what it does.
    public func submit(nudge: Bool = false) async {
        await voice?.finishDictation(into: self)
        if isAwaitingAnswer, attachments.isEmpty, opening == nil, let question = conversation.openQuestion {
            await answer(question.conversation)
        } else if isStreaming, !nudge, attachments.isEmpty {
            await queuePrompt()
        } else {
            await sendPrompt(interrupt: nudge)
        }
    }

    /// The digits press the answers of an open question, with Option also while something is typed.
    func answers(with event: NSEvent, isTyping: Bool) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .control, .option, .shift])
        guard flags == .option || flags.isEmpty && !isTyping, !event.isARepeat, let open = conversation.openQuestion,
              let digit = event.charactersIgnoringModifiers?.first?.wholeNumberValue
        else { return false }
        let choices = open.question.choices(copy)
        guard choices.indices.contains(digit - 1) else { return false }
        Task {
            do {
                try await sendAnswer(conversationId: open.conversation, answer: choices[digit - 1])
            } catch {
                showToast("\(copy.composer.answerNotSent): \(error.localizedDescription)", kind: .error)
            }
        }
        return true
    }

    private func answer(_ conversation: UInt64) async {
        let text = composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        let draft = Draft(text: composerText)
        composerText = ""
        do {
            try await sendAnswer(conversationId: conversation, answer: text)
        } catch {
            keep(draft, after: .failed)
            showToast("\(copy.composer.answerNotSent): \(error.localizedDescription)", kind: .error)
        }
    }

    public func sendPrompt(interrupt: Bool = false) async {
        guard !isCardStarting else { return }
        var trimmed = composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { trimmed = askContext?.defaultPrompt ?? "" }
        guard !trimmed.isEmpty || !attachments.isEmpty else { return }

        var draft = Draft(text: composerText, attachments: attachments, hint: composerHint, context: askContext)
        let message = withCardChanges(trimmed, &draft)
        let number = open(composerTarget)

        composerText = ""
        attachments = []
        composerHint = nil
        askContext = nil

        await inOrder(draft) { [draft] in await self.deliver(message, draft, on: number, interrupt: interrupt) }
    }

    /// Text that does not come from the composer. It is there afterwards if it could not be sent.
    func sendPromptText(_ text: String, to target: Target, isSpoken: Bool = false) async {
        let draft = Draft(text: text, isSpoken: isSpoken)
        let number = open(target)
        await inOrder(draft) { await self.deliver(text, draft, on: number) }
    }

    private struct Draft {
        var text: String
        var attachments: [ComposerAttachment] = []
        var hint: String?
        var context: AskContext?
        /// What it tells of the cards, see `CardInputs.tell`.
        var changes: UUID?
        /// The daemon answers it for the ear, and it begins a conversation where none is open.
        var isSpoken = false
    }

    /// The lines about changes on a card that go along with what is in the composer. They are of the
    /// conversation on screen, so none go to one that is still being opened. And an answer to a question
    /// of Computer, as which the daemon takes a message then, says nothing but itself.
    var cardChanges: [String] {
        opening == nil && !isAwaitingAnswer ? conversation.cards.inputs.lines(beside: composerText) : []
    }

    func leaveCardChanges() { conversation.cards.inputs.leave(beside: composerText) }

    /// `text` as it is sent, with the changes that go along.
    private func withCardChanges(_ text: String, _ draft: inout Draft) -> String {
        guard opening == nil, !isAwaitingAnswer else { return text }
        let (lines, message) = conversation.cards.inputs.tell(with: text)
        draft.changes = message
        return copy.card.message(text, changes: lines)
    }

    /// What came back and is still in the composer. More comes after it, as it was sent.
    @ObservationIgnored private var returned = (text: "", files: Set<UUID>())

    /// Back into the composer with what was not sent, before what was typed since.
    private func keep(_ draft: Draft, after arrival: Arrival, says: Bool = true) {
        guard arrival != .there else { return }
        if let changes = draft.changes { conversation.cards.inputs.takeBack(changes) }
        var files = draft.attachments
        if arrival == .left {
            // What the prompt was opened for is over.
            files.removeAll { draft.context?.attachments.contains($0.path) == true }
            if says { showToast(copy.composer.notSent, kind: .warning) }
        } else if askContext == nil {
            askContext = draft.context
            composerHint = composerHint ?? draft.hint
        }
        let join = { (texts: [String]) in texts.filter { !$0.isEmpty }.joined(separator: "\n\n") }
        var typed = composerText
        if typed == returned.text || typed.hasPrefix(returned.text + "\n\n") {
            typed = String(typed.dropFirst(returned.text.count + 2))
        } else {
            returned.text = ""
        }
        returned.text = join([returned.text, draft.text])
        composerText = join([returned.text, typed])
        attachments.insert(contentsOf: files, at: attachments.prefix { returned.files.contains($0.id) }.count)
        returned.files.formUnion(files.map(\.id))
    }

    private func deliver(_ text: String, _ draft: Draft, on number: Int, interrupt: Bool = false) async -> Arrival {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let attachments = draft.attachments.map(\.path)
        guard !trimmed.isEmpty || !attachments.isEmpty else { return .there }
        let arrival = await arrive(at: number)
        guard arrival == .there else { return arrival }

        let replyTo = conversation.newestTurn
        // The daemon decides which conversation the first request of a prompt belongs to, unless it is
        // about something else than the last one.
        let isNew = replyTo == nil && (!isPrompt || draft.isSpoken || draft.context?.attachments.isEmpty == false)

        localStreamSeq &+= 1
        let fallbackLocalId = "local-\(localStreamSeq)"
        lastArrival = Task { try? await Task.sleep(for: .seconds(30)) }
        asking = Stream(page: number, draft: draft, arrival: lastArrival)
        if activeThread == nil { page.content = .thread(nil) }

        var fields: [String: AnyCodable] = [
            "prompt": .string(trimmed),
            "interrupt": .bool(interrupt || draft.context?.steer == true),
            "new_conversation": .bool(isNew),
        ]
        if let replyTo {
            fields["reply_to"] = .uint(replyTo)
        }
        if draft.isSpoken { fields["source"] = "voice" }
        if !attachments.isEmpty {
            let encodedAttachments: [AnyCodable] = attachments.map { path in
                let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
                let isImage = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp", "heic"].contains(ext)
                return .object([
                    "kind": .string(isImage ? "image" : "file"),
                    "path": .string(path),
                ])
            }
            fields["attachments"] = .array(encodedAttachments)
        }

        do {
            let data = try await bridge.send(command: "ask", fields: fields)
            defer { asking = nil }
            if let sid = Self.streamId(in: data), streams[sid] == nil { streams[sid] = asking }
            // The same thread can have been opened again.
            guard page.number == number || replyTo.map({ isOnPage($0) }) == true else {
                leave(streamOf: data)
                return .there
            }
            claim(streamOf: data)
            if let data { askStarted(data, showsTurn: false) }

            // Show optimistic card using the bridge's exact localId ("stream-<id>") so subsequent
            // stream_start / stream_chunk / stream_done events bind onto this card seamlessly.
            if let optimistic = data?["optimisticTurn"]?.objectValue {
                showOptimistic(optimistic)
            } else {
                let optimisticPayload: [String: AnyCodable] = [
                    "optimistic": .bool(true),
                    "localId": .string(fallbackLocalId),
                    "prompt": .string(trimmed),
                    "profile": "default",
                    "createdAt": .string("Just now"),
                ]
                tell("stream_start", optimisticPayload)
            }
        } catch {
            lastArrival?.cancel()
            asking = nil
            guard page.number == number else {
                reportLost(error.localizedDescription)
                return .left
            }
            page.stream = conversation.liveStream.map(String.init)
            tell("stream_error", [
                "localId": .string(fallbackLocalId),
                "message": .string(error.localizedDescription),
            ])
            showToast(error.localizedDescription, kind: .error)
            return .failed
        }
        return .there
    }

    /// What the bridge says when a turn is on its way, to `ask` and to a control of a card.
    func askStarted(_ data: AnyCodable, showsTurn: Bool = true) {
        if showsTurn {
            // The page can be another by now, and it can follow another turn: the composer goes on
            // acting on that one.
            let card = data["optimisticTurn"]?["conversationId"]?.uint64Value ?? data["conversationId"]?.uint64Value
            guard let card, conversation.shows(turn: card) else { return leave(streamOf: data) }
            claim(streamOf: data)
            if conversation.liveStream != nil {
                if let optimistic = data["optimisticTurn"]?.objectValue { showOptimistic(optimistic) }
                return
            }
        }
        follow(streamOf: data)
        if let tid = data["turn_id"]?.uint64Value ?? data["turnId"]?.uint64Value {
            page.turn = tid
        }
        if let cid = data["conversation_id"]?.uint64Value ?? data["conversationId"]?.uint64Value {
            page.conversation = cid
        }
        if showsTurn, let optimistic = data["optimisticTurn"]?.objectValue { showOptimistic(optimistic) }
    }

    private func claim(streamOf data: AnyCodable?) {
        guard let sid = Self.streamId(in: data) else { return }
        streams[sid, default: Stream()].page = page.number
    }

    /// It can have ended before the reply that names it.
    private func follow(streamOf data: AnyCodable?) {
        if let sid = Self.streamId(in: data), streams[sid]?.hasEnded != true { page.stream = sid }
    }

    private func leaveStreams(of page: Int) {
        for (sid, stream) in streams where stream.page == page && !stream.hasEnded { leave(stream: sid) }
    }

    private func leave(streamOf data: AnyCodable?) {
        if let sid = Self.streamId(in: data) { leave(stream: sid) }
    }

    /// The turn goes on in the daemon. One that it does not have yet is let go of when it begins.
    private func leave(stream sid: String) {
        streams[sid, default: Stream()].page = nil
        if streams[sid]?.isSettled == true { letGo(ofStream: sid) }
    }

    /// Another process of the bridge, whose streams count from 1 again. What was asked of the one before
    /// has failed already, and nothing more comes on its streams.
    private func bridgeStarted(_ number: UInt64) {
        let isFirst = bridgeNumber == 0
        bridgeNumber = number
        guard !isFirst else { return }
        // Nothing here follows that turn any more. An ask can be what has started this process.
        page.stream = nil
        let lost = streams.filter { !$0.value.isSettled }.sorted { (UInt64($0.key) ?? 0) < (UInt64($1.key) ?? 0) }
        streams = [:]
        conversation.receive(.bridgeStarted, stream: nil)
        for (_, stream) in lost { settle(stream, isLost: true, isUnsure: true) }
        Task { await self.refreshStatus() }
    }

    /// The next message can go out. What the daemon has not taken is there to be sent again.
    private func settle(_ stream: Stream, isLost: Bool, isUnsure: Bool) {
        stream.arrival?.cancel()
        guard isLost, let draft = stream.draft else { return }
        if isUnsure { showToast(copy.fail.mayHaveArrived, kind: .warning) }
        keep(draft, after: stream.page == page.number ? .failed : .left, says: !isUnsure)
    }

    private func showOptimistic(_ turn: [String: AnyCodable]) {
        var turn = turn
        turn["optimistic"] = .bool(true)
        tell("stream_start", turn)
    }

    public func queuePrompt() async {
        guard !isCardStarting else { return }
        let trimmed = composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        // The daemon finds the conversation from any of its turns. While another thread is loaded, it is
        // meant for that one.
        guard opening == nil, let convId = runningTurn ?? page.conversation else {
            await sendPrompt(interrupt: false)
            return
        }

        var draft = Draft(text: trimmed)
        let message = withCardChanges(trimmed, &draft)
        composerText = ""
        await inOrder(draft) { await self.queue(message, for: convId) }
    }

    private func queue(_ trimmed: String, for convId: UInt64) async -> Arrival {
        do {
            let reply = try await bridge.send(command: "queue_prompt", fields: [
                "conversation_id": .uint(convId),
                "prompt": .string(trimmed),
            ])
            let message = InboxMessage(
                atMs: Int64(Date().timeIntervalSince1970 * 1000), text: trimmed, turnId: reply?["turnId"]?.uint64Value
            )
            conversation.receive(.queued(conversationId: convId, message: message), stream: nil)
            return .there
        } catch {
            showToast("\(copy.composer.notQueued): \(error.localizedDescription)", kind: .error)
            return .failed
        }
    }

    /// Takes a message back that waits, and for a nudge sends it ahead of what Computer does now.
    func act(_ action: QueueAction, on message: InboxMessage) async {
        guard let turn = message.turnId else { return }
        let page = page.number
        let problem = action == .nudge ? copy.composer.notNudged : copy.composer.notRemoved
        if action == .nudge, isAwaitingAnswer { return showToast(problem, kind: .warning) }
        do {
            // By its own number this stops it alone, and only while it waits.
            let reply = try await bridge.send(command: "cancel_thread", fields: ["conversation_id": .uint(turn)])
            guard reply?["cancelledId"]?.uint64Value == turn else { return showToast(problem, kind: .warning) }
        } catch {
            return showToast("\(problem): \(error.localizedDescription)", kind: .error)
        }
        conversation.receive(.withdrawn(turnId: turn), stream: nil)
        if action == .nudge { await nudge(message.text, on: page) }
    }

    private func nudge(_ text: String, on page: Int) async {
        let draft = Draft(text: text)
        await inOrder(draft) {
            // While a question is open, the daemon takes whatever is sent as the answer to it. One can have come
            // since the button was pressed.
            guard self.page.number != page || !self.isAwaitingAnswer else {
                self.showToast(self.copy.composer.notNudged, kind: .warning)
                return .failed
            }
            return await self.deliver(text, draft, on: page, interrupt: true)
        }
    }

    func attach(to conversationId: UInt64) async throws {
        await detachActiveStream()
        let number = page.number
        let data = try await bridge.send(command: "attach", fields: [
            "conversation_id": .uint(conversationId),
        ])
        guard page.number == number else { return leave(streamOf: data) }
        claim(streamOf: data)
        page.conversation = conversationId
        follow(streamOf: data)
    }

    public func detachActiveStream() async {
        guard let sidStr = page.stream, let sid = UInt64(sidStr) else { return }
        page.stream = nil
        conversation.receive(.detached, stream: sid)
        streams[sidStr, default: Stream()].page = nil
        if streams[sidStr]?.isSettled == true { await bridge.detach(stream: sid, of: bridgeNumber) }
    }

    /// Close the prompt's thread, which goes on in the daemon and ends in a notification. What was
    /// typed but not sent stays for the next time.
    public func leaveThread() {
        leaveStreams(of: page.number)
        toasts = []
        pageHeight = 0
        setAskContext(nil)
        closePage()
    }

    /// Replaces that of the last time. What the user has attached stays, like what they have typed.
    public func setAskContext(_ context: AskContext?, attachments files: [ComposerAttachment] = []) {
        if let old = askContext {
            attachments.removeAll { old.attachments.contains($0.path) }
            composerHint = nil
        }
        guard var context else {
            askContext = nil
            return
        }
        context.attachments = files.map(\.path)
        attachments = files + attachments
        composerHint = context.hint
        askContext = context
    }

    /// The daemon says nothing about a request that never reached it, and its page is not there any more.
    private func reportLost(_ message: String) {
        guard isPrompt else { return showToast(message, kind: .error) }
        Task {
            _ = await notifications.present(
                PresentNotificationRequest(title: "Request didn't reach Computer", body: message)
            )
        }
    }

    private func letGo(ofStream sid: String) {
        guard let number = UInt64(sid) else { return }
        let bridgeNumber = bridgeNumber
        Task { await bridge.detach(stream: number, of: bridgeNumber) }
    }

    /// Stop the turn on screen, or the given conversation.
    public func cancelActiveStream(conversationId: UInt64? = nil) async {
        var targets = [UInt64]()
        if let conversationId {
            targets = [conversationId]
        } else {
            // A turn that has no number yet is stopped when it gets one.
            stops += 1
            if asking?.page == page.number { asking?.isStopped = true }
            for (sid, stream) in streams where stream.page == page.number && !stream.isSettled {
                streams[sid]?.isStopped = true
            }
            // The conversation first, which takes the queued prompts along. It can be unknown, or
            // an earlier turn of the thread, and then only the turn's own number stops anything.
            targets = conversation.runningTurns
            if !targets.isEmpty, let convId = page.conversation, !targets.contains(convId) { targets.insert(convId, at: 0) }
        }
        await cancel(targets, says: conversationId != nil)
    }

    private func cancel(_ targets: [UInt64], says: Bool = false) async {
        do {
            for target in targets {
                _ = try await bridge.send(command: "cancel_thread", fields: ["conversation_id": .uint(target)])
            }
            // The turn on screen says so itself.
            if says { showToast(copy.turn.cancelled, kind: .info) }
        } catch {
            showToast("\(copy.composer.notStopped): \(error.localizedDescription)", kind: .error)
        }
    }

    public func answerQuestion(conversationId: UInt64, answer: String) async {
        let trimmed = answer.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        do {
            try await sendAnswer(conversationId: conversationId, answer: trimmed)
        } catch {
            showToast("\(copy.composer.answerNotSent): \(error.localizedDescription)", kind: .error)
        }
    }

    func sendAnswer(conversationId: UInt64, answer: String) async throws {
        _ = try await bridge.send(command: "answer_question", fields: [
            "conversation_id": .uint(conversationId),
            "answer": .string(answer),
        ])
        await notifications.dismiss(DismissNotificationRequest(conversationId: conversationId, turnId: nil))
    }

    // MARK: - Code Snippets & Widgets

    public func runCode(
        code: String,
        lang: String,
        codeIndex: Int? = nil,
        turnId: UInt64? = nil,
        blockId: String? = nil,
        confirmed: Bool = false
    ) async {
        var fields: [String: AnyCodable] = [
            "code": .string(code),
            "lang": .string(lang),
            "confirmed": .bool(confirmed),
        ]
        if let codeIndex { fields["code_index"] = .int(Int64(codeIndex)) }
        if let turnId { fields["turn_id"] = .uint(turnId) }
        if let blockId { fields["block_id"] = .string(blockId) }

        do {
            let res = try await bridge.send(command: "run_code", fields: fields)
            let denied = res?["denied"]?.boolValue ?? false
            if denied {
                let reason = res?["denyReason"]?.stringValue
                    ?? res?["deny_reason"]?.stringValue
                    ?? "Execution blocked by safety policy"
                var evPayload: [String: AnyCodable] = [
                    "ok": .bool(false),
                    "denied": .bool(true),
                    "exitCode": .int(126),
                    "error": .string(reason),
                ]
                if let blockId { evPayload["blockId"] = .string(blockId) }
                if let codeIndex { evPayload["codeIndex"] = .int(Int64(codeIndex)) }
                if let turnId { evPayload["turnId"] = .uint(turnId) }
                tell("code_run_finished", evPayload)
                showToast(reason, kind: .warning)
                return
            }

            let needsConfirm = res?["needsConfirm"]?.boolValue
                ?? res?["needs_confirm"]?.boolValue
                ?? res?["needsConfirmation"]?.boolValue
                ?? res?["needs_confirmation"]?.boolValue
                ?? false
            if needsConfirm && !confirmed {
                let preview = res?["preview"]?.stringValue
                    ?? res?["confirmPreview"]?.stringValue
                    ?? res?["confirm_preview"]?.stringValue
                    ?? code
                snippetConfirmRequest = SnippetConfirmState(
                    code: code,
                    lang: lang,
                    preview: preview,
                    codeIndex: codeIndex,
                    turnId: turnId,
                    blockId: blockId
                )
                return
            }

            // When confirmed, viewer-bridge replies `{ "started": true }` and emits async
            // `code_run_started` / `code_run_finished` events. Only dispatch immediately if
            // a synchronous exit result was returned directly.
            if res?["started"]?.boolValue == true {
                return
            }

            var evPayload: [String: AnyCodable] = res?.objectValue ?? [:]
            if let blockId, evPayload["blockId"] == nil { evPayload["blockId"] = .string(blockId) }
            if let codeIndex, evPayload["codeIndex"] == nil { evPayload["codeIndex"] = .int(Int64(codeIndex)) }
            if let turnId, evPayload["turnId"] == nil { evPayload["turnId"] = .uint(turnId) }
            tell("code_run_finished", evPayload)
        } catch {
            var evPayload: [String: AnyCodable] = [
                "ok": .bool(false),
                "exitCode": .int(1),
                "error": .string(error.localizedDescription),
            ]
            if let blockId { evPayload["blockId"] = .string(blockId) }
            if let codeIndex { evPayload["codeIndex"] = .int(Int64(codeIndex)) }
            if let turnId { evPayload["turnId"] = .uint(turnId) }
            tell("code_run_finished", evPayload)
        }
    }

    public func confirmSnippetRun() async {
        guard let req = snippetConfirmRequest else { return }
        snippetConfirmRequest = nil
        await runCode(
            code: req.code,
            lang: req.lang,
            codeIndex: req.codeIndex,
            turnId: req.turnId,
            blockId: req.blockId,
            confirmed: true
        )
    }

    public func cancelSnippetConfirm() {
        guard let req = snippetConfirmRequest else { return }
        snippetConfirmRequest = nil
        var evPayload: [String: AnyCodable] = [
            "ok": .bool(false),
            "cancelled": .bool(true),
            "exitCode": .int(130),
        ]
        if let blockId = req.blockId { evPayload["blockId"] = .string(blockId) }
        if let codeIndex = req.codeIndex { evPayload["codeIndex"] = .int(Int64(codeIndex)) }
        if let turnId = req.turnId { evPayload["turnId"] = .uint(turnId) }
        tell("code_run_finished", evPayload)
    }

    // MARK: - reMarkable, Local Images & Status

    public func sendToRemarkable(url: String, title: String, requestId: String) async {
        do {
            let res = try await bridge.send(command: "send_to_remarkable", fields: [
                "url": .string(url),
                "title": .string(title),
                "request_id": .string(requestId),
            ])
            // viewer-bridge replies `{ "started": true }` and emits async `remarkable_result`.
            if res?["started"]?.boolValue == true {
                return
            }
            let ok = res?["ok"]?.boolValue ?? true
            let message = res?["message"]?.stringValue ?? (ok ? "Sent to reMarkable" : "Failed to send to reMarkable")
            tell("remarkable_result", [
                "requestId": .string(requestId),
                "url": .string(url),
                "ok": .bool(ok),
                "message": .string(message),
            ])
            showToast(message, kind: ok ? .success : .error)
        } catch {
            tell("remarkable_result", [
                "requestId": .string(requestId),
                "url": .string(url),
                "ok": .bool(false),
                "message": .string(error.localizedDescription),
            ])
            showToast("reMarkable send failed: \(error.localizedDescription)", kind: .error)
        }
    }

    public func resolveLocalImage(uri: String) async throws -> LocalImageResult {
        try await bridge.send(
            command: "resolve_local_image",
            fields: ["uri": .string(uri)],
            as: LocalImageResult.self
        )
    }

    public func refreshStatus() async {
        do {
            let live = try await bridge.send(command: "status", as: BridgeStatus.self)
            // What no stream here follows begins, asks and ends unnoticed.
            let states = { (threads: [ViewerActiveThread]) in threads.map { "\($0.turnId) \($0.status) \($0.pendingQuestion?.question ?? "")" } }
            let hasChanged = Set(states(status.activeThreads)) != Set(states(live.activeThreads))
            status = live
            if hasChanged { await loadHistory(quietly: true) }
        } catch {
            status.daemonConnected = false
        }
    }

    // MARK: - Conversations

    /// What the app itself has to say to its conversation.
    private func tell(_ type: String, _ payload: [String: AnyCodable]) {
        conversation.receive(type, payload, stream: nil)
    }

    // MARK: - Find

    func find(backwards: Bool) async {
        guard !findQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return endFind() }
        hasFindMatch = await conversation.view.find(findQuery, backwards: backwards)
    }

    func endFind() {
        hasFindMatch = nil
        conversation.view.endFind()
    }

    // MARK: - Keyboard Shortcut Actions (Vim Normal Mode)

    /// Copy active thread / turn reference (`#<id>`) to the system clipboard (`#` shortcut).
    public func copyActiveThreadId() {
        let targetId = selectedTurnId
            ?? activeThread?.latestTurnId
            ?? activeThread?.primaryConversationId
            ?? page.conversation

        guard let targetId else {
            showToast(copy.action.nothingToCopy, kind: .info)
            return
        }

        let formatted = "#\(targetId)"
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(formatted, forType: .string)
        showToast(copy.action.copied, kind: .success)
    }

    /// Copy the latest rendered answer (or standalone markdown) as Markdown (`y`) or plain text (`Y`).
    public func copyLatestAnswer(plain: Bool) {
        guard let (markdown, _) = latestAnswerMarkdownAndTitle() else {
            showToast(copy.action.nothingToCopy, kind: .info)
            return
        }
        let textToCopy = plain ? Self.markdownToPlainText(markdown) : markdown
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(textToCopy, forType: .string)
        showToast(copy.action.copied, kind: .success)
    }

    /// Save the latest rendered answer to the configured Obsidian vault (`v` shortcut).
    public func saveLatestAnswerToVault() {
        guard let (markdown, title) = latestAnswerMarkdownAndTitle() else {
            showToast("No answer to save to vault", kind: .info)
            return
        }
        Task {
            do {
                let res = try await self.bridge.send(command: "save_to_vault", fields: [
                    "content": .string(markdown),
                    "mode": .string("append"),
                    "title": .string(title),
                ])
                let message = res?["message"]?.stringValue ?? "Saved to Obsidian vault"
                self.showToast(message.isEmpty ? "Saved to Obsidian vault" : message, kind: .success)
            } catch {
                self.showToast("Failed to save to vault: \(error.localizedDescription)", kind: .error)
            }
        }
    }

    /// Toggle per-turn metadata info strip (`I` shortcut).
    public func toggleTurnInfo() {
        bootFlags.showTurnInfo.toggle()
        syncLook()
        showToast(bootFlags.showTurnInfo ? "Turn info shown" : "Turn info hidden", kind: .info)
    }

    /// Toggle editorial drop caps (`D` shortcut).
    public func toggleDropCap() {
        bootFlags.dropCap.toggle()
        keepsDropCaps = bootFlags.dropCap
        syncLook()
        showToast(bootFlags.dropCap ? "Drop caps enabled" : "Drop caps disabled", kind: .info)
    }

    private func latestAnswerMarkdownAndTitle() -> (markdown: String, title: String)? {
        // The loaded thread does not know of what was asked since.
        if let markdown = conversation.lastAnswer {
            let title = conversation.state.thread?.title.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return (markdown, title.isEmpty ? copy.brand.app : title)
        }
        if let doc = standaloneMarkdown {
            let trimmed = doc.markdown.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                let title = doc.title.trimmingCharacters(in: .whitespacesAndNewlines)
                return (doc.markdown, title.isEmpty ? "Document" : title)
            }
        }
        return nil
    }

    private static func markdownToPlainText(_ markdown: String) -> String {
        var text = markdown.replacingOccurrences(of: "\r\n", with: "\n")

        // Remove fenced code block delimiter lines while keeping code content.
        text = text.replacingOccurrences(
            of: #"(?m)^[ \t]*```[^\n]*\n?"#,
            with: "",
            options: .regularExpression
        )
        // Images: ![alt](url) -> alt
        text = text.replacingOccurrences(
            of: #"!\[([^\]]*)\]\([^)]+\)"#,
            with: "$1",
            options: .regularExpression
        )
        // Links: [label](url) -> label
        text = text.replacingOccurrences(
            of: #"\[([^\]]+)\]\([^)]+\)"#,
            with: "$1",
            options: .regularExpression
        )
        // ATX headings: ### Heading -> Heading
        text = text.replacingOccurrences(
            of: #"(?m)^[ \t]*#{1,6}[ \t]+"#,
            with: "",
            options: .regularExpression
        )
        // Blockquotes: > quote -> quote
        text = text.replacingOccurrences(
            of: #"(?m)^[ \t]*>[ \t]?"#,
            with: "",
            options: .regularExpression
        )
        // Inline code ticks, bold/italic/strikethrough markers
        text = text.replacingOccurrences(of: #"`([^`]+)`"#, with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: #"\*\*([^*]+)\*\*"#, with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: #"__([^_]+)__"#, with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: #"~~([^~]+)~~"#, with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: #"(?<!\*)\*([^*\n]+)\*(?!\*)"#, with: "$1", options: .regularExpression)
        // Collapse 3+ consecutive newlines
        text = text.replacingOccurrences(of: #"\n{3,}"#, with: "\n\n", options: .regularExpression)

        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    // MARK: - Async Bridge Event Handling

    private func startBridgeEventLoopIfNeeded() {
        guard eventLoopTask == nil else { return }
        eventLoopTask = Task { @MainActor [weak self] in
            guard let self else { return }
            let number = await self.bridge.follow { [weak self] in self?.bridgeStarted($0) }
            if self.bridgeNumber == 0 { self.bridgeNumber = number }
            let stream = await self.bridge.eventStream()
            for await event in stream {
                if Task.isCancelled { break }
                self.handleBridgeEvent(event)
            }
        }
    }

    /// What the wave shows of a turn.
    private func noteProgress(of event: String, payload: [String: AnyCodable]) {
        guard event == "stream_progress" else { return }
        // The daemon repeats the step that it is at.
        let step = payload["status"]?.stringValue
        if step != lastStep { stepCount += 1 }
        lastStep = step
    }

    func handleBridgeEvent(_ ev: BridgeEvent) {
        onBridgeEvent(ev)
        let payloadDict = ev.data?.objectValue ?? [:]
        guard ev.bridge == 0 || ev.bridge >= bridgeNumber else { return }
        // The app has said it in its own words.
        var isUnsure = false
        if let sid = ev.streamId {
            let begins = ["stream_start", "stream_snapshot"].contains(ev.event)
            let ends = ["stream_done", "stream_error", "stream_attach_ended", "stream_taken"].contains(ev.event)
            let turn = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value
            if begins || ends, streams[sid] == nil {
                // It can come before the reply that names it, and only one ask waits for that. Whether
                // it is really what was asked for, the conversation knows.
                var stream = (ev.event == "stream_snapshot" ? nil : asking) ?? Stream()
                if isOnPage(payloadDict["conversationId"]?.uint64Value ?? payloadDict["conversation_id"]?.uint64Value, turn) {
                    stream.page = page.number
                }
                streams[sid] = stream
            }
            let before = streams[sid]
            if ends { streams[sid]?.hasEnded = true }
            if begins || ends, let before, !before.isSettled {
                streams[sid]?.isSettled = true
                isUnsure = before.draft != nil && turn == nil && payloadDict["connectionLost"]?.boolValue == true
                settle(before, isLost: ev.event == "stream_error", isUnsure: isUnsure)
                if before.isStopped, let turn = begins ? turn : payloadDict["takenBy"]?.uint64Value {
                    Task { await self.cancel([turn]) }
                }
            }
            // It was asked for on a page before this one.
            if let before, before.page != page.number {
                if begins { letGo(ofStream: sid) }
                if ev.event == "stream_error", !before.isSettled, !isUnsure {
                    reportLost(payloadDict["message"]?.stringValue ?? "")
                }
                guard ends else { return }
                Task {
                    await self.refreshStatus()
                    await self.loadHistory()
                }
                return
            }
        }
        conversation.receive(ev.event, payloadDict, stream: ev.streamId.flatMap(UInt64.init))
        if let sid = ev.streamId, ["stream_start", "stream_snapshot", "stream_done"].contains(ev.event),
           let turn = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value ?? payloadDict["id"]?.uint64Value,
           !conversation.shows(turn: turn)
        {
            // The composer acts on what is on the screen, and this turn is not.
            leave(stream: sid)
            if page.stream == sid { page.stream = conversation.liveStream.map(String.init) }
            Task {
                await self.refreshStatus()
                await self.loadHistory()
            }
            return
        }
        noteProgress(of: ev.event, payload: payloadDict)
        // Steering cancels a turn that another one has already replaced, and of two turns one ends first.
        let isOther = ev.streamId != nil && page.stream != nil && ev.streamId != page.stream

        switch ev.event {
        case "stream_snapshot":
            if let sid = ev.streamId { page.stream = sid }
            if let cid = payloadDict["conversationId"]?.uint64Value ?? payloadDict["conversation_id"]?.uint64Value {
                page.conversation = cid
            }

        case "stream_start":
            if let sid = ev.streamId { page.stream = sid }
            if let cid = payloadDict["conversationId"]?.uint64Value ?? payloadDict["conversation_id"]?.uint64Value {
                page.conversation = cid
            }
            if let tid = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value ?? payloadDict["id"]?.uint64Value {
                page.turn = tid
            }

        case "remarkable_result":
            if let msg = payloadDict["message"]?.stringValue, !msg.isEmpty {
                let ok = payloadDict["ok"]?.boolValue ?? true
                showToast(msg, kind: ok ? .success : .error)
            }

        case "toast":
            if let msg = payloadDict["message"]?.stringValue, !msg.isEmpty {
                let rawKind = (payloadDict["kind"]?.stringValue ?? "info").lowercased()
                let kind: ToastItem.Kind = switch rawKind {
                case "success", "ok": .success
                case "warn", "warning": .warning
                case "error": .error
                default: .info
                }
                showToast(msg, kind: kind)
            }

        case "stream_done":
            if !isOther {
                page.stream = conversation.liveStream.map(String.init)
                page.turn = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value
                    ?? payloadDict["id"]?.uint64Value ?? page.turn
            }
            noteSeen()
            Task {
                await self.refreshStatus()
                await self.loadHistory()
            }

        case "stream_error":
            guard !isOther else { return }
            page.stream = conversation.liveStream.map(String.init)
            if !isUnsure, let message = payloadDict["message"]?.stringValue, !message.isEmpty {
                showToast(message, kind: message.hasPrefix("Request cancelled") ? .info : .error)
            }
            Task { await self.refreshStatus() }

        case "stream_taken":
            // A running turn took the prompt in, and answers it on its own stream.
            guard !isOther else { break }
            // The conversation has the turn's stream, or attaches to it. The page may be another by now.
            page.stream = conversation.liveStream.map(String.init)
            // The daemon chose the conversation, and it is not on the screen yet.
            if let turn = payloadDict["takenBy"]?.uint64Value, !conversation.shows(turn: turn) {
                _ = open(turn)
            }

        case "stream_attach_ended":
            if !isOther { page.stream = conversation.liveStream.map(String.init) }
            Task {
                await self.refreshStatus()
                await self.loadHistory()
            }

        case "bridge_disconnected":
            status.daemonConnected = false

        default:
            break
        }
    }

    // MARK: - Toasts & Helpers

    /// Tell the user something, in a notification of macOS if it lets the app show any.
    public func showToast(_ message: String, kind: ToastItem.Kind = .info, path: String? = nil) {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        Task {
            let isLasting = kind == .error || kind == .warning || path != nil
            if await notifications.tell(trimmed, lasting: isLasting, revealing: path) { return }
            showInWindow(ToastItem(kind: kind, message: trimmed, path: path))
        }
    }

    private func showInWindow(_ toast: ToastItem) {
        toasts.append(toast)
        if toasts.count > 4 {
            toasts.removeFirst(toasts.count - 4)
        }
        let toastId = toast.id
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(toast.path == nil ? 3.5 : 6))
            self?.dismissToast(toastId)
        }
    }

    public func dismissToast(_ id: UUID) {
        toasts.removeAll { $0.id == id }
    }

    private func updateWindowTitle(_ name: String) {
        let title = !name.isEmpty ? name : showsList ? copy.list.all : copy.brand.app
        windowTitle = title
        onWindowCommand?(.setTitle(title))
    }

    private func scheduleResumeStateSave() {
        scrollSaveTask?.cancel()
        scrollSaveTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(800))
            guard !Task.isCancelled, let self else { return }

            let place = self.conversation.view.readingPlace
            SavedReading.save(place, openedBy: self.selectedTurnId)
            var fields: [String: AnyCodable] = [
                "view_mode": "thread",
                // For a document. A turn has a place.
                "scroll_y": .double(place == nil ? self.lastScrollY : 0),
            ]
            if let tid = self.selectedTurnId {
                fields["turn_id"] = .uint(tid)
            }
            if let file = self.standaloneMarkdown?.filePath {
                fields["file"] = .string(file)
            }
            _ = try? await self.bridge.send(command: "save_view_state", fields: fields)
        }
    }
}
