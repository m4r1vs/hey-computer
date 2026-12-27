import AppKit
import Foundation
import Observation
import Security
import UniformTypeIdentifiers
import ViewerConversation
import ViewerShared

// MARK: - Navigation & UI Models (Consumed by Wave 3A SwiftUI Views)

public enum SidebarTab: String, CaseIterable, Identifiable, Sendable {
    case threads
    case projects
    case schedules
    case memory
    case coding

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .threads: return SharedCopy.fallback.sections.conversations
        case .projects: return SharedCopy.fallback.sections.projects
        case .schedules: return SharedCopy.fallback.sections.schedules
        case .memory: return SharedCopy.fallback.sections.memory
        case .coding: return SharedCopy.fallback.sections.coding
        }
    }

    public var systemImage: String {
        switch self {
        case .threads: return "bubble.left.and.text.bubble.right"
        case .projects: return "folder"
        case .schedules: return "clock.arrow.circlepath"
        case .memory: return "brain"
        case .coding: return "terminal"
        }
    }
}

public enum CanvasMode: Equatable, Sendable {
    case empty
    case thread
    case markdown
    case projectHub
    case scheduleDetail
    case memoryEditor
    case codingSessions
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
    public var todayJournalPath: String
    public var activatedDayPlanDates: [String]
    public var assetsDir: String?
    public var startBridgeJs: String?
    public var dropCap: Bool
    public var showTurnInfo: Bool
    public var vaultDir: String?
    public var stateDir: String?

    public init(
        remarkableAvailable: Bool = false,
        remarkableDir: String = "/Reading/Morning Brief",
        todayJournalPath: String = BootFlags.defaultTodayJournalPath(),
        activatedDayPlanDates: [String] = [],
        assetsDir: String? = nil,
        startBridgeJs: String? = nil,
        dropCap: Bool = false,
        showTurnInfo: Bool = false,
        vaultDir: String? = nil,
        stateDir: String? = nil
    ) {
        self.remarkableAvailable = remarkableAvailable
        self.remarkableDir = remarkableDir
        self.todayJournalPath = todayJournalPath
        self.activatedDayPlanDates = activatedDayPlanDates
        self.assetsDir = assetsDir
        self.startBridgeJs = startBridgeJs
        self.dropCap = dropCap
        self.showTurnInfo = showTurnInfo
        self.vaultDir = vaultDir
        self.stateDir = stateDir
    }

    public static func defaultTodayJournalPath() -> String {
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return "Journal/\(formatter.string(from: Date())).md"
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
    /// Streams that the prompt closed. Each is let go once the daemon has taken the request: before
    /// that, the request would be lost with it.
    private var streamsLeft: Set<String> = []
    /// Counts the pages that were opened. What was asked for on one must not act on the next one.
    private var pageNumber = 0
    /// The turn whose thread is being loaded.
    private var opening: UInt64?
    /// How many asks of this page wait for the bridge to name their stream.
    private var asksUnderWay = 0
    /// The numbers of streams are those of this process of the bridge.
    private var bridgeNumber: UInt64 = 0
    /// Of pages that were left. They still say when their turn has ended.
    private var streamsElsewhere: Set<String> = []
    /// Which a reply has named as those of this page.
    private var streamsHere: Set<String> = []
    /// The daemon has their request. Before that, the bridge would drop it with the stream.
    private var streamsBegun: Set<String> = []
    /// The native view has loaded something that the web canvas does not have.
    private var isCanvasBehind = false
    private var leavesNextStream = false

    /// Per-session 64-hex random token bound into `START_BRIDGE_JS` for authenticating `WKWebView` messages.
    public let ipcToken: String

    // Navigation & primary view state
    public var selectedTab: SidebarTab = .threads {
        didSet { if selectedTab == .threads, takenWhileAway != nil { showTaken() } }
    }
    /// The running turn that took a prompt in while the user looked at another tab. It is loaded
    /// when they come back, unless they open something else.
    private var takenWhileAway: UInt64?
    public var sidebarVisible: Bool = false
    public var sidebarSelectionIndex: Int = 0
    public var canvasMode: CanvasMode = .empty
    public var selectedTurnId: UInt64?
    public var activeThread: ViewerThread?
    public var standaloneMarkdown: StandaloneMarkdownDocument?
    public var historyFeed: ViewerHistoryFeed = ViewerHistoryFeed()
    public var recallQuery: String = ""
    public var projects: [ViewerProjectSummary] = []
    public var selectedProject: ViewerProjectDetail?
    public var selectedProjectPage: ProjectPagePreview?
    public var projectMemoryDraft: String = ""
    public var projectMemoryDirty: Bool = false
    public var saveActiveMemoryTrigger: Int = 0
    public var schedules: [ViewerScheduleSummary] = []
    public var selectedSchedule: ViewerScheduleDetail?
    public var memorySnapshot: MemorySnapshot?
    public var memoryDraft: String = ""
    public var memoryDirty: Bool = false
    public var codingSessions: [CodingSessionItem] = []
    public var status: BridgeStatus = BridgeStatus()
    public var windowTitle: String = SharedCopy.fallback.brand.app
    public var isLoading: Bool = false
    public var isBooted: Bool = false
    public var isWindowVisible: Bool = false

    // Live streaming state
    public var activeStreamId: String?
    public var isStreaming: Bool = false {
        didSet {
            if !isStreaming { isAwaitingAnswer = false }
            conversation?.isSending = isStreaming || isCardStarting
        }
    }
    /// A card was used, and the turn that it starts is not there yet. What the composer sent now would
    /// go before it.
    var isCardStarting = false {
        didSet { conversation?.isSending = isStreaming || isCardStarting }
    }
    /// The running turn has asked something and goes on only after an answer.
    public private(set) var isAwaitingAnswer: Bool = false
    /// Counts the steps of all turns.
    public private(set) var stepCount: Int = 0
    private var lastStep: String?
    /// An answer is being made. Not so while the turn waits for the user.
    public var isWorking: Bool { isStreaming && !isAwaitingAnswer }
    /// Whether something was asked since the last new thread.
    public var hasThread: Bool { isStreaming || canvasMode == .thread }
    public var activeConversationId: UInt64?
    /// The turn being answered. Unknown until the daemon has accepted the request.
    public var streamingTurnId: UInt64?
    /// Stop was pressed before the turn had a number.
    @ObservationIgnored private var stopsNextTurn = false
    public var queuedPrompts: [InboxMessage] = []

    // Composer state
    public var composerText: String = ""
    public var profileThinkingLabels: [String: String] = SharedCopy.fallback.defaultThinkingLabels
    public var selectedProjectSlug: String?
    public var attachments: [ComposerAttachment] = []
    public var composerFocusTrigger: Int = 0
    public var composerHint: String?
    /// What the prompt was opened for, until it is sent or left
    public private(set) var askContext: AskContext?

    // Canvas bridge & overlay state
    public var isCanvasReady: Bool = false
    public var isWebViewInputFocused: Bool = false
    public var onCanvasEvent: ((String, [String: Any]) -> Void)?
    public var onWindowCommand: ((WindowCommand) -> Void)?
    public var snippetConfirmRequest: SnippetConfirmState?
    public var exportSheetVisible: Bool = false
    public var shortcutsSheetVisible: Bool = false
    public var findVisible: Bool = false
    public var findQuery: String = ""
    public var toasts: [ToastItem] = []
    public var bootFlags: BootFlags = BootFlags()
    public var lastScrollY: Double = 0

    // Internal background tasks & queues
    private var pendingCanvasEvents: [(type: String, payload: [String: AnyCodable])] = []
    private var eventLoopTask: Task<Void, Never>?
    private var statusPollingTask: Task<Void, Never>?
    private var scrollSaveTask: Task<Void, Never>?
    private var bootTask: Task<Void, Never>?
    private var localStreamSeq: UInt64 = 0

    /// The native view of the conversation, if it is switched on. See `NativeConversation`.
    @ObservationIgnored private(set) var conversation: ConversationModel?
    /// Whether it is what the window shows, instead of the web canvas.
    public private(set) var showsNativeConversation = false
    /// An event of the bridge goes to it with its stream, and not again with what the canvas gets.
    @ObservationIgnored private var isHandlingBridgeEvent = false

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
        self.ipcToken = Self.generateRandomHexToken(byteCount: 32)
        let loadedCopy = CanvasAssetResolver.sharedCopyData(bootAssetsDir: nil)
            .flatMap { try? SharedCopy(data: $0) } ?? .fallback
        self.copy = loadedCopy
        self.windowTitle = loadedCopy.brand.app
        self.profileThinkingLabels = loadedCopy.defaultThinkingLabels

        self.themeManager.onThemeChanged = { [weak self] themePayload, palettePayload in
            guard let self else { return }
            self.dispatchCanvasEvent("theme_changed", payload: themePayload)
            self.dispatchCanvasEvent("palette_changed", payload: palettePayload)
            self.syncNativeLook()
        }
        if NativeConversation.isOn, !isPrompt { startNativeConversation() }
    }

    private func startNativeConversation() {
        let conversation = makeConversation()
        conversation.onShownNatively = { [weak self] in self?.showNatively($0) }
        conversation.view.onScroll = { [weak self] in self?.noteScroll(to: $0) }
        conversation.isSending = isStreaming
        self.conversation = conversation
        syncNativeLook()
    }

    private func showNatively(_ isShown: Bool) {
        showsNativeConversation = isShown
        guard !isShown, isCanvasBehind, opening == nil, canvasMode == .thread, let turn = lastTurnId else { return }
        isCanvasBehind = false
        Task { await self.selectTurn(turn) }
    }

    /// Back to the web canvas is at once. The native view needs another bridge, if this one was started
    /// without it. An answer that is on its way would break off, so then it comes with the next thread
    /// that is opened.
    func chooseNativeConversation(_ isOn: Bool) async {
        NativeConversation.choose(isOn)
        guard !isOn || !isStreaming, followNativeChoice() else { return }
        // Neither view has what only the other one was told.
        if canvasMode == .thread, let turn = lastTurnId { await selectTurn(turn) }
    }

    /// Whether anything had to change.
    @discardableResult
    private func followNativeChoice() -> Bool {
        guard !isPrompt, NativeConversation.isOn != (conversation != nil) else { return false }
        if NativeConversation.isOn {
            startNativeConversation()
        } else {
            conversation = nil
            showsNativeConversation = false
            isCardStarting = false
        }
        return true
    }

    private func syncNativeLook() {
        guard let conversation else { return }
        conversation.setLook(pageLook, accent: Self.accent(of: themeManager.effectivePalette))
        conversation.thinkingLabels = profileThinkingLabels
        conversation.showsInfo = bootFlags.showTurnInfo
    }

    private func noteScroll(to y: CGFloat) {
        lastScrollY = max(0, y)
        scheduleResumeStateSave()
    }

    // MARK: - Cryptographic Token & Bridge JS

    public static func generateRandomHexToken(byteCount: Int = 32) -> String {
        var bytes = [UInt8](repeating: 0, count: byteCount)
        let status = SecRandomCopyBytes(kSecRandomDefault, byteCount, &bytes)
        if status != errSecSuccess {
            var rng = SystemRandomNumberGenerator()
            for idx in bytes.indices {
                bytes[idx] = UInt8.random(in: 0...255, using: &rng)
            }
        }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    public static func constantTimeEqual(_ lhs: String, _ rhs: String) -> Bool {
        let a = Array(lhs.utf8)
        let b = Array(rhs.utf8)
        guard a.count == b.count, !a.isEmpty else { return false }
        var diff: UInt8 = 0
        for i in 0..<a.count {
            diff |= a[i] ^ b[i]
        }
        return diff == 0
    }

    /// Return `START_BRIDGE_JS` bound to `self.ipcToken` for `.atDocumentStart` injection into `WKWebView`.
    public func resolvedStartBridgeJs() -> String {
        let template = bootFlags.startBridgeJs ?? Self.fallbackStartBridgeJsTemplate
        return template.replacingOccurrences(of: "__HC_IPC_TOKEN__", with: ipcToken)
    }

    /// Authenticate a raw `WKScriptMessage` JSON envelope `{ token, payload }` in constant time
    /// and dispatch its payload to `handleCanvasMessage(_:)`.
    @discardableResult
    public func verifyAndHandleWebMessage(_ rawJSON: String) -> Bool {
        guard let data = rawJSON.data(using: .utf8),
              let envelope = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let token = envelope["token"] as? String,
              Self.constantTimeEqual(token, ipcToken),
              let payload = envelope["payload"] as? [String: Any]
        else {
            return false
        }
        handleCanvasMessage(payload)
        return true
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
                self.showToast("Could not connect to Hey Computer: \(error.localizedDescription)", kind: .error)
            }
            await self.refreshStatus()
            await self.loadHistory(query: self.recallQuery)
        }
        bootTask = task
        await task.value
        bootTask = nil
    }

    private func applyBootPayload(_ payload: BootPayload) {
        if let copyData = CanvasAssetResolver.sharedCopyData(bootAssetsDir: payload.assetsDir),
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
            historyFeed = history
        }
        if !payload.projects.isEmpty {
            projects = payload.projects
        }
        if !payload.schedules.isEmpty {
            schedules = payload.schedules
        }
        if let mem = payload.memory {
            memorySnapshot = mem
            memoryDraft = mem.targetContent
            memoryDirty = false
        }
        bootFlags = BootFlags(
            remarkableAvailable: payload.remarkableAvailable,
            remarkableDir: payload.remarkableDir.isEmpty ? "/Reading/Morning Brief" : payload.remarkableDir,
            todayJournalPath: payload.todayJournalPath.isEmpty
                ? BootFlags.defaultTodayJournalPath()
                : payload.todayJournalPath,
            activatedDayPlanDates: payload.activatedDayPlanDates,
            assetsDir: payload.assetsDir,
            startBridgeJs: payload.startBridgeJs,
            dropCap: payload.dropCap,
            showTurnInfo: bootFlags.showTurnInfo,
            vaultDir: payload.vaultDir,
            stateDir: payload.stateDir
        )
        themeManager.applyBootPalette(payload.palette, systemDarkOverride: payload.systemDark)
        syncBootFlagsToCanvas()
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
                try? await Task.sleep(for: .seconds(10))
                guard !Task.isCancelled, let self, self.isWindowVisible else { break }
                await self.refreshStatus()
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
            syncBootFlagsToCanvas()
        }

        onWindowCommand?(.showAndFocus)
        if !isBooted {
            await boot()
        }

        if req.newThread {
            startNewThread(projectSlug: req.project, focusComposer: true)
        } else if let turnId = req.turnId {
            selectedTab = .threads
            await selectTurn(turnId)
            if activeThread == nil, let fallbackFile = req.file, !fallbackFile.isEmpty {
                await openMarkdownFile(fallbackFile)
            }
        } else if let filePath = req.file, !filePath.isEmpty {
            selectedTab = .threads
            await openMarkdownFile(filePath)
        } else if let projectSlug = req.project, !projectSlug.isEmpty {
            selectedTab = .projects
            sidebarVisible = true
            await loadProjects()
            await openProject(projectSlug)
        } else if req.projects {
            selectedTab = .projects
            sidebarVisible = true
            await loadProjects()
        } else if let scheduleTarget = req.schedule, !scheduleTarget.isEmpty {
            selectedTab = .schedules
            sidebarVisible = true
            await loadSchedules()
            await openSchedule(scheduleTarget)
        } else if req.schedules {
            selectedTab = .schedules
            sidebarVisible = true
            await loadSchedules()
        } else if req.memory {
            selectedTab = .memory
            sidebarVisible = true
            canvasMode = .memoryEditor
            await loadMemory()
        } else if let recall = req.recall {
            selectedTab = .threads
            sidebarVisible = true
            recallQuery = recall
            await loadHistory(query: recall)
        } else if req.history {
            selectedTab = .threads
            sidebarVisible = true
            await loadHistory(query: recallQuery)
        } else if req.resume {
            await resumeLastView()
        } else if activeThread == nil && standaloneMarkdown == nil {
            // Default open with no prior view: open most recent history item if available
            await loadHistory(query: "")
            if let firstActive = historyFeed.activeThreads.first {
                await selectTurn(firstActive.turnId)
            } else if let first = historyFeed.items.first {
                await selectTurn(first.turnId)
            }
        }

        if req.focusComposer {
            triggerComposerFocus()
        }
        await refreshStatus()
    }

    private func resumeLastView() async {
        do {
            let bootRes = try await bridge.send(
                command: "boot",
                fields: ["resume": .bool(true)],
                as: BootPayload.self
            )
            applyBootPayload(bootRes)
            guard let resume = bootRes.resumeState else {
                await openLatestThreadFallback(bootThread: bootRes.thread)
                return
            }
            switch resume.viewMode {
            case "project_detail":
                selectedTab = .projects
                await loadProjects()
                if let slug = resume.projectSlug, !slug.isEmpty {
                    await openProject(slug)
                }
            case "projects_overview":
                selectedTab = .projects
                await loadProjects()
            case "schedule_inspector":
                selectedTab = .schedules
                await loadSchedules()
                if let target = resume.scheduleTarget, !target.isEmpty {
                    await openSchedule(target)
                }
            case "schedules_overview":
                selectedTab = .schedules
                await loadSchedules()
            default:
                selectedTab = .threads
                if let tid = resume.turnId, tid > 0 {
                    await selectTurn(
                        tid, scrollY: resume.scrollY > 0 ? resume.scrollY : nil, place: NativeConversation.place(openedBy: tid)
                    )
                } else if let file = resume.file, !file.isEmpty {
                    let expanded = (file as NSString).expandingTildeInPath
                    if FileManager.default.fileExists(atPath: expanded) {
                        await openMarkdownFile(expanded)
                    } else {
                        await openLatestThreadFallback(bootThread: bootRes.thread)
                    }
                } else {
                    await openLatestThreadFallback(bootThread: bootRes.thread)
                }
            }
        } catch {
            await openLatestThreadFallback(bootThread: nil)
        }
    }

    private func openLatestThreadFallback(bootThread: ViewerThread?) async {
        selectedTab = .threads
        if let tid = bootThread?.latestTurnId, tid > 0 {
            await selectTurn(tid)
            return
        }
        if historyFeed.activeThreads.isEmpty && historyFeed.items.isEmpty {
            await loadHistory(query: "")
        }
        if let firstActive = historyFeed.activeThreads.first {
            await selectTurn(firstActive.turnId)
        } else if let first = historyFeed.items.first {
            await selectTurn(first.turnId)
        }
    }

    // MARK: - History & Threads

    public func loadHistory(query: String? = nil, limit: Int = 50) async {
        let effectiveQuery = query ?? recallQuery
        if let query {
            recallQuery = query
        }
        do {
            let feed = try await bridge.send(
                command: "load_history",
                fields: [
                    "query": .string(effectiveQuery),
                    "limit": .int(Int64(limit)),
                ],
                as: ViewerHistoryFeed.self
            )
            historyFeed = feed
        } catch {
            showToast("Failed to load conversations: \(error.localizedDescription)", kind: .error)
        }
    }

    public func selectTurn(_ turnId: UInt64, scrollY: Double? = nil) async {
        await selectTurn(turnId, scrollY: scrollY, place: nil)
    }

    private func selectTurn(_ turnId: UInt64, scrollY: Double?, place: ConversationView.Place?) async {
        let page = turnPage()
        opening = turnId
        isLoading = true
        defer {
            if page == pageNumber {
                isLoading = false
                opening = nil
            }
        }
        takenWhileAway = nil
        selectedTab = .threads
        let before = selectedTurnId
        selectedTurnId = turnId
        standaloneMarkdown = nil
        followNativeChoice()

        do {
            if conversation != nil, await bridge.provideSegments() {
                // Its streams have ended with it. The turns go on, and are attached to again.
                streamingTurnId = nil
                isStreaming = false
            }
            let thread = try await bridge.send(
                command: "load_thread",
                fields: ["turn_id": .uint(turnId)],
                as: ViewerThread.self
            )
            // Something else was opened since.
            guard page == pageNumber else { return }
            // A turn of the page before can have begun meanwhile, and named itself.
            selectedTurnId = turnId
            if activeStreamId == nil {
                streamingTurnId = nil
                isStreaming = false
            }
            isCanvasBehind = false
            activeThread = thread
            canvasMode = .thread
            selectedProjectSlug = thread.projectSlug
            activeConversationId = thread.primaryConversationId
            updateWindowTitle(thread.title)

            if let threadVal = try? AnyCodable.fromEncodable(thread) {
                var payload: [String: AnyCodable] = [
                    "thread": threadVal,
                    "activeTurnId": .uint(turnId),
                    "activatedDayPlanDates": .array(bootFlags.activatedDayPlanDates.map(AnyCodable.string)),
                ]
                if let scrollY {
                    payload["scrollY"] = .double(scrollY)
                }
                dispatchCanvasEvent("thread_loaded", payload: payload, place: place)
            }
            opening = nil

            if let conversation {
                // It attaches itself, unless it follows the turn already.
                if !conversation.follows(activeStreamId.flatMap(UInt64.init)) { await detachActiveStream() }
            } else if let activeCid = thread.activeConversationId, activeCid > 0 {
                await attachToConversation(activeCid)
            } else {
                // Else the composer keeps acting on the thread that was open before.
                await detachActiveStream()
            }
            await notifications.dismiss(DismissNotificationRequest(conversationId: thread.primaryConversationId, turnId: turnId))
        } catch {
            guard page == pageNumber else { return }
            // The page is still the one before.
            selectedTurnId = before
            showToast("Failed to load turn #\(turnId): \(error.localizedDescription)", kind: .error)
        }
    }

    /// For the native view, which knows better than the window when something is missing. The canvas
    /// would lose the reader's place.
    func reloadThread(at turnId: UInt64) async throws {
        let thread = try await bridge.send(
            command: "load_thread",
            fields: ["turn_id": .uint(turnId)],
            as: ViewerThread.self
        )
        // Then something else is needed by now. Two threads could come in the wrong order.
        try Task.checkCancellation()
        // Something else may have been opened since.
        guard let conversation, conversation.isShownNatively, conversation.shows(turn: turnId) else { return }
        activeThread = thread
        isCanvasBehind = true
        updateWindowTitle(thread.title)
        conversation.receive("thread_loaded", ["thread": try AnyCodable.fromEncodable(thread)], stream: nil)
    }

    /// What sets the tab may be about to open something else, which goes first.
    private func showTaken() {
        Task {
            guard selectedTab == .threads, let turn = takenWhileAway else { return }
            await selectTurn(turn)
        }
    }

    public func openMarkdownFile(_ path: String) async {
        takenWhileAway = nil
        isLoading = true
        defer { isLoading = false }
        do {
            let result = try await bridge.send(
                command: "render_markdown_file",
                fields: ["path": .string(path)]
            )
            let title = result?["title"]?.stringValue ?? URL(fileURLWithPath: path).lastPathComponent
            let resolvedPath = result?["filePath"]?.stringValue ?? path
            let html = result?["html"]?.stringValue ?? ""
            let markdown = result?["markdown"]?.stringValue ?? ""
            let doc = StandaloneMarkdownDocument(title: title, filePath: resolvedPath, html: html, markdown: markdown)
            standaloneMarkdown = doc
            activeThread = nil
            selectedTurnId = nil
            canvasMode = .markdown
            updateWindowTitle(title)

            dispatchCanvasEvent("markdown_loaded", payload: [
                "title": .string(title),
                "filePath": .string(resolvedPath),
                "html": .string(html),
            ])
        } catch {
            showToast("Failed to open Markdown file: \(error.localizedDescription)", kind: .error)
        }
    }

    public func startNewThread(projectSlug: String? = nil, focusComposer: Bool = true) {
        _ = turnPage()
        opening = nil
        isLoading = false
        if let activeStreamId { streamsElsewhere.insert(activeStreamId) }
        takenWhileAway = nil
        selectedTab = .threads
        selectedTurnId = nil
        activeThread = nil
        standaloneMarkdown = nil
        activeConversationId = nil
        streamingTurnId = nil
        stopsNextTurn = false
        activeStreamId = nil
        isStreaming = false
        queuedPrompts = []
        canvasMode = .empty
        if let projectSlug {
            selectedProjectSlug = projectSlug
        }
        updateWindowTitle("")
        dispatchCanvasEvent("clear_canvas", payload: [
            "title": .string(copy.brand.app),
            "subtitle": .string(copy.ask.emptySubtitle),
        ])
        if focusComposer {
            triggerComposerFocus()
        }
    }

    public func triggerComposerFocus(hint: String? = nil) {
        if let hint, !hint.isEmpty {
            composerHint = hint
        }
        composerFocusTrigger += 1
    }

    // MARK: - Prompting, Streaming, Queuing, Questions & Cancellation

    /// The last turn of the thread on screen, also when it failed or is still running. The loaded
    /// thread does not know of what was asked since, and a reply to an older turn is a branch that
    /// leaves out the later ones.
    var lastTurnId: UInt64? {
        if let opening { return opening }
        return [activeThread?.latestTurnId, selectedTurnId, streamingTurnId].compactMap(\.self).max()
    }

    /// Another page. Its number tells a reply that was asked for on this one that it comes too late.
    private func turnPage() -> Int {
        pageNumber += 1
        asksUnderWay = 0
        streamsHere = []
        return pageNumber
    }

    /// Whether a turn is of the conversation on screen, by its number, that of the conversation, or that
    /// of the turn it replies to.
    private func isOnPage(_ ids: UInt64?...) -> Bool {
        let ids = ids.compactMap(\.self)
        // What comes while a thread is loaded is sorted out when it is there.
        guard !ids.isEmpty, opening == nil, asksUnderWay == 0 else { return true }
        let own = (activeThread?.turns.map(\.turnId) ?? [])
            + [activeThread?.primaryConversationId, activeConversationId, selectedTurnId, streamingTurnId]
        return ids.contains { id in own.contains(id) || conversation?.shows(turn: id) ?? false }
    }

    private static func streamId(in data: AnyCodable?) -> String? {
        let id = data?["streamId"] ?? data?["stream_id"]
        return id?.uint64Value.map(String.init) ?? id?.stringValue
    }

    public func sendPrompt(interrupt: Bool = false) async {
        guard !isCardStarting else { return }
        var trimmed = composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { trimmed = askContext?.defaultPrompt ?? "" }
        guard !trimmed.isEmpty || !attachments.isEmpty else { return }

        let attachmentPaths = attachments.map(\.path)
        let project = selectedProjectSlug
        let replyTo = lastTurnId ?? askContext?.replyTo
        let interrupt = interrupt || askContext?.steer == true
        // The daemon decides which conversation the first request of a prompt belongs to, unless it is
        // about something else than the last one.
        let isNew = replyTo == nil && (!isPrompt || askContext?.attachments.isEmpty == false)

        composerText = ""
        attachments = []
        composerHint = nil
        askContext = nil

        await sendPromptText(
            trimmed,
            projectSlug: project,
            replyTo: isNew ? nil : replyTo,
            interrupt: interrupt,
            newConversation: isNew,
            hidePrompt: false,
            attachments: attachmentPaths
        )
    }

    public func sendPromptText(
        _ text: String,
        profile: String? = nil,
        projectSlug: String? = nil,
        replyTo: UInt64? = nil,
        interrupt: Bool = false,
        newConversation: Bool = false,
        hidePrompt: Bool = false,
        attachments: [String] = [],
        page: Int? = nil
    ) async {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty || !attachments.isEmpty else { return }

        localStreamSeq &+= 1
        let fallbackLocalId = "local-\(localStreamSeq)"
        // What a card sends can be for a page that was left while the card waited.
        let page = page ?? pageNumber
        if page == pageNumber {
            isStreaming = true
            takenWhileAway = nil
            streamingTurnId = nil
            stopsNextTurn = false
            canvasMode = .thread
            asksUnderWay += 1
        }

        let effectiveProfile = (profile ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedProfile: String? =
            (effectiveProfile.isEmpty || effectiveProfile.caseInsensitiveCompare("auto") == .orderedSame)
            ? nil
            : effectiveProfile

        var fields: [String: AnyCodable] = [
            "prompt": .string(trimmed),
            "interrupt": .bool(interrupt),
            "new_conversation": .bool(newConversation),
            "hide_prompt": .bool(hidePrompt),
        ]
        if let normalizedProfile {
            fields["profile"] = .string(normalizedProfile)
        }
        if let replyTo, !newConversation {
            fields["reply_to"] = .uint(replyTo)
        }
        if let slug = projectSlug ?? selectedProjectSlug, !slug.isEmpty {
            fields["project_slug"] = .string(slug)
        }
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
            if page == pageNumber { asksUnderWay = max(0, asksUnderWay - 1) }
            if let sid = data?["streamId"]?.uint64Value.map(String.init) {
                if leavesNextStream {
                    leavesNextStream = false
                    streamsLeft.insert(sid)
                }
                if streamsLeft.contains(sid) { return }
            }
            if page != pageNumber {
                guard let replyTo, !newConversation, opening == nil, isOnPage(replyTo) else { return leave(streamOf: data) }
                // The same thread was opened again.
                isStreaming = true
            }
            claim(streamOf: data)
            if let data { askStarted(data, showsTurn: false) }

            // Show optimistic card using the bridge's exact localId ("stream-<id>") so subsequent
            // stream_start / stream_chunk / stream_done events bind onto this card seamlessly.
            if let optimistic = data?["optimisticTurn"]?.objectValue {
                showOptimistic(optimistic)
            } else {
                var optimisticPayload: [String: AnyCodable] = [
                    "optimistic": .bool(true),
                    "localId": .string(fallbackLocalId),
                    "prompt": .string(trimmed),
                    "hidePrompt": .bool(hidePrompt),
                    "profile": .string(normalizedProfile ?? "default"),
                    "createdAt": .string("Just now"),
                ]
                if let slug = projectSlug ?? selectedProjectSlug, !slug.isEmpty {
                    optimisticPayload["projectSlug"] = .string(slug)
                }
                dispatchCanvasEvent("stream_start", payload: optimisticPayload)
            }
        } catch {
            if leavesNextStream {
                leavesNextStream = false
                reportLost(error.localizedDescription)
                return
            }
            guard page == pageNumber else { return showToast(error.localizedDescription, kind: .error) }
            asksUnderWay = max(0, asksUnderWay - 1)
            isStreaming = false
            activeStreamId = nil
            dispatchCanvasEvent("stream_error", payload: [
                "localId": .string(fallbackLocalId),
                "message": .string(error.localizedDescription),
            ])
            showToast(error.localizedDescription, kind: .error)
        }
    }

    /// What the bridge says when a turn is on its way, to `ask` and to a control of a card.
    func askStarted(_ data: AnyCodable, showsTurn: Bool = true) {
        if showsTurn, let conversation {
            // The page can be another by now, and it can follow another turn: the composer goes on
            // acting on that one.
            let card = data["optimisticTurn"]?["conversationId"]?.uint64Value ?? data["conversationId"]?.uint64Value
            guard let card, opening == nil, conversation.shows(turn: card) else { return leave(streamOf: data) }
            claim(streamOf: data)
            if conversation.liveStream != nil {
                if let optimistic = data["optimisticTurn"]?.objectValue { showOptimistic(optimistic) }
                return
            }
        }
        if let sidNum = data["streamId"]?.uint64Value ?? data["stream_id"]?.uint64Value {
            activeStreamId = String(sidNum)
        } else if let sidStr = data["streamId"]?.stringValue ?? data["stream_id"]?.stringValue {
            activeStreamId = sidStr
        }
        if let tid = data["turn_id"]?.uint64Value ?? data["turnId"]?.uint64Value {
            streamingTurnId = tid
            selectedTurnId = tid
        }
        if let cid = data["conversation_id"]?.uint64Value ?? data["conversationId"]?.uint64Value {
            activeConversationId = cid
        }
        guard showsTurn else { return }
        isStreaming = true
        if let optimistic = data["optimisticTurn"]?.objectValue { showOptimistic(optimistic) }
    }

    private func claim(streamOf data: AnyCodable?) {
        guard let sid = Self.streamId(in: data) else { return }
        streamsElsewhere.remove(sid)
        streamsHere.insert(sid)
    }

    private func leave(streamOf data: AnyCodable?) {
        if let sid = Self.streamId(in: data) { leave(stream: sid) }
    }

    /// The turn goes on in the daemon. One that it does not have yet is let go of when it begins.
    private func leave(stream sid: String) {
        streamsElsewhere.insert(sid)
        if streamsBegun.contains(sid) { letGo(ofStream: sid) }
    }

    /// Another process of the bridge, whose streams count from 1 again. What was asked of the one before
    /// has failed already, and nothing more comes on its streams.
    private func bridgeStarted(_ number: UInt64) {
        let isFirst = bridgeNumber == 0
        bridgeNumber = number
        guard !isFirst else { return }
        activeStreamId = nil
        // Nothing here follows that turn any more. An ask can be what has started this process.
        if asksUnderWay == 0 { isStreaming = false }
        streamsElsewhere = []
        streamsHere = []
        streamsBegun = []
        streamsLeft = []
        conversation?.receive(.bridgeStarted, stream: nil)
        Task { await self.refreshStatus() }
    }

    private func showOptimistic(_ turn: [String: AnyCodable]) {
        var turn = turn
        turn["optimistic"] = .bool(true)
        dispatchCanvasEvent("stream_start", payload: turn)
    }

    public func queuePrompt() async {
        guard !isCardStarting else { return }
        let trimmed = composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        // The daemon finds the conversation from any of its turns.
        guard let convId = streamingTurnId ?? activeConversationId ?? activeThread?.primaryConversationId else {
            await sendPrompt(interrupt: false)
            return
        }

        composerText = ""
        do {
            _ = try await bridge.send(command: "queue_prompt", fields: [
                "conversation_id": .uint(convId),
                "prompt": .string(trimmed),
            ])
            let msg = InboxMessage(atMs: Int64(Date().timeIntervalSince1970 * 1000), from: "user", text: trimmed)
            queuedPrompts.append(msg)
            dispatchCanvasEvent("stream_inbox_queued", payload: [
                "conversationId": .uint(convId),
                "message": .object([
                    "at_ms": .int(msg.atMs),
                    "from": .string(msg.from),
                    "text": .string(msg.text),
                ]),
            ])
            showToast("Queued follow-up prompt", kind: .info)
        } catch {
            composerText = trimmed
            showToast("Failed to queue prompt: \(error.localizedDescription)", kind: .error)
        }
    }

    public func attachToConversation(_ conversationId: UInt64) async {
        // Best effort: thread may have completed right before attach.
        try? await attach(to: conversationId)
    }

    func attach(to conversationId: UInt64) async throws {
        await detachActiveStream()
        let page = pageNumber
        let data = try await bridge.send(command: "attach", fields: [
            "conversation_id": .uint(conversationId),
        ])
        guard page == pageNumber else { return leave(streamOf: data) }
        claim(streamOf: data)
        activeConversationId = conversationId
        if let sidNum = data?["streamId"]?.uint64Value ?? data?["stream_id"]?.uint64Value {
            activeStreamId = String(sidNum)
            isStreaming = true
        } else if let sidStr = data?["streamId"]?.stringValue ?? data?["stream_id"]?.stringValue {
            activeStreamId = sidStr
            isStreaming = true
        }
    }

    public func detachActiveStream() async {
        streamingTurnId = nil
        stopsNextTurn = false
        guard let sidStr = activeStreamId, let sid = UInt64(sidStr) else { return }
        activeStreamId = nil
        isStreaming = false
        conversation?.receive(.detached, stream: sid)
        streamsElsewhere.insert(sidStr)
        if streamsBegun.contains(sidStr) { await bridge.detach(stream: sid, of: bridgeNumber) }
    }

    /// Close the prompt's thread, which goes on in the daemon and ends in a notification. What was
    /// typed but not sent stays for the next time.
    public func leaveThread() {
        if isStreaming {
            if let sid = activeStreamId {
                streamsLeft.insert(sid)
                if streamingTurnId != nil { letGo(ofStream: sid) }
            } else {
                leavesNextStream = true
            }
        }
        toasts = []
        pageHeight = 0
        setAskContext(nil)
        startNewThread(focusComposer: false)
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

    /// The daemon says nothing about a request that never reached it, and the prompt is closed.
    private func reportLost(_ message: String) {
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
        var targets: [UInt64]
        if let conversationId {
            targets = [conversationId]
        } else if let turnId = streamingTurnId {
            // The conversation first, which takes the queued prompts along. It can be unknown, or
            // an earlier turn of the thread, and then only the turn's own number stops anything.
            targets = [turnId]
            if let convId = activeConversationId, convId != turnId { targets.insert(convId, at: 0) }
        } else {
            stopsNextTurn = isStreaming
            return
        }

        do {
            for target in targets {
                _ = try await bridge.send(command: "cancel_thread", fields: ["conversation_id": .uint(target)])
            }
            // The turn on screen says so itself.
            if conversationId != nil { showToast("Cancellation requested", kind: .info) }
        } catch {
            showToast("Cancel failed: \(error.localizedDescription)", kind: .error)
        }
    }

    private func stopIfAsked() {
        guard stopsNextTurn, streamingTurnId != nil else { return }
        stopsNextTurn = false
        Task { await cancelActiveStream() }
    }

    public func answerQuestion(conversationId: UInt64, answer: String) async {
        let trimmed = answer.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        do {
            try await sendAnswer(conversationId: conversationId, answer: trimmed)
        } catch {
            dispatchCanvasEvent("question_answer_error", payload: [
                "conversationId": .uint(conversationId),
                "message": .string(error.localizedDescription),
            ])
            showToast("Failed to send answer: \(error.localizedDescription)", kind: .error)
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
                dispatchCanvasEvent("code_run_finished", payload: evPayload)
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
            dispatchCanvasEvent("code_run_finished", payload: evPayload)
        } catch {
            var evPayload: [String: AnyCodable] = [
                "ok": .bool(false),
                "exitCode": .int(1),
                "error": .string(error.localizedDescription),
            ]
            if let blockId { evPayload["blockId"] = .string(blockId) }
            if let codeIndex { evPayload["codeIndex"] = .int(Int64(codeIndex)) }
            if let turnId { evPayload["turnId"] = .uint(turnId) }
            dispatchCanvasEvent("code_run_finished", payload: evPayload)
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
        dispatchCanvasEvent("code_run_finished", payload: evPayload)
    }

    public func handleWidgetAction(widgetKind: String, action: String, payload: AnyCodable?) async {
        var fields: [String: AnyCodable] = [
            "widget_kind": .string(widgetKind),
            "action": .string(action),
        ]
        if let payload {
            fields["payload"] = payload
        }
        if let convId = activeConversationId ?? activeThread?.primaryConversationId {
            fields["conversation_id"] = .uint(convId)
        }
        if let turnId = selectedTurnId ?? activeThread?.latestTurnId {
            fields["turn_id"] = .uint(turnId)
        }
        // Another thread can be on screen when the reply comes.
        let (page, last) = (pageNumber, lastTurnId)

        do {
            let res = try await bridge.send(command: "widget_action", fields: fields)
            if let message = res?["toast"]?.stringValue ?? res?["message"]?.stringValue, !message.isEmpty {
                showToast(message, kind: .success)
            }
            if let dates = res?["activatedDayPlanDates"]?.arrayValue ?? res?["activated_day_plan_dates"]?.arrayValue {
                let parsed = dates.compactMap(\.stringValue)
                if !parsed.isEmpty {
                    let merged = Array(Set(bootFlags.activatedDayPlanDates + parsed)).sorted()
                    bootFlags.activatedDayPlanDates = merged
                    dispatchCanvasEvent("widget_ack", payload: [
                        "activatedDayPlanDates": .array(merged.map(AnyCodable.string)),
                    ])
                }
            }
            if let followUpPrompt = res?["followUpPrompt"]?.stringValue
                ?? res?["follow_up_prompt"]?.stringValue
                ?? res?["sendPrompt"]?.stringValue
                ?? res?["send_prompt"]?.stringValue,
               !followUpPrompt.isEmpty
            {
                let hide = res?["followUpHidePrompt"]?.boolValue
                    ?? res?["follow_up_hide_prompt"]?.boolValue
                    ?? res?["hidePrompt"]?.boolValue
                    ?? res?["hide_prompt"]?.boolValue
                    ?? true
                let profile = res?["followUpProfile"]?.stringValue
                    ?? res?["follow_up_profile"]?.stringValue
                    ?? res?["profile"]?.stringValue
                await sendPromptText(
                    followUpPrompt,
                    profile: profile,
                    replyTo: last,
                    newConversation: last == nil,
                    hidePrompt: hide,
                    page: page
                )
            }
        } catch {
            showToast("Widget action failed: \(error.localizedDescription)", kind: .error)
        }
    }

    // MARK: - Projects

    public func loadProjects(includeAll: Bool = false) async {
        _ = includeAll
        do {
            let raw = try await bridge.send(command: "load_projects")
            if let wrapped = raw?["projects"] {
                projects = try wrapped.decode([ViewerProjectSummary].self)
            } else if let raw {
                projects = try raw.decode([ViewerProjectSummary].self)
            }
        } catch {
            showToast("Failed to load projects: \(error.localizedDescription)", kind: .error)
        }
    }

    public func openProject(_ slug: String) async {
        isLoading = true
        defer { isLoading = false }
        selectedTab = .projects
        selectedProjectSlug = slug
        selectedProjectPage = nil

        do {
            let detail = try await bridge.send(
                command: "open_project",
                fields: ["slug": .string(slug)],
                as: ViewerProjectDetail.self
            )
            selectedProject = detail
            projectMemoryDraft = detail.memory.targetContent
            projectMemoryDirty = false
            canvasMode = .projectHub
            updateWindowTitle(detail.summary.title)

            dispatchCanvasEvent("project_hub_loaded", payload: [
                "title": .string(detail.summary.title),
                "relPath": .string(detail.summary.hubRelPath),
                "html": .string(detail.hubHtml),
            ])
        } catch {
            showToast("Failed to open project `\(slug)`: \(error.localizedDescription)", kind: .error)
        }
    }

    public func previewProjectPage(slug: String, relPath: String) async {
        do {
            let preview = try await bridge.send(
                command: "preview_project_page",
                fields: [
                    "slug": .string(slug),
                    "rel_path": .string(relPath),
                ],
                as: ProjectPagePreview.self
            )
            selectedProjectPage = preview
            canvasMode = .projectHub
            dispatchCanvasEvent("project_hub_loaded", payload: [
                "title": .string(preview.title),
                "relPath": .string(preview.relPath),
                "html": .string(preview.html),
            ])
        } catch {
            showToast("Failed to preview page: \(error.localizedDescription)", kind: .error)
        }
    }

    public func saveProjectMemory(slug: String, content: String) async {
        do {
            let raw = try await bridge.send(
                command: "save_project_memory",
                fields: [
                    "slug": .string(slug),
                    "content": .string(content),
                ]
            )
            let snapshot: MemorySnapshot
            if let wrapped = raw?["memory"] {
                snapshot = try wrapped.decode(MemorySnapshot.self)
            } else if let raw {
                snapshot = try raw.decode(MemorySnapshot.self)
            } else {
                throw BridgeError.decodingFailed("Missing memory snapshot in save_project_memory reply")
            }
            if var detail = selectedProject, detail.summary.slug == slug {
                detail.memory = snapshot
                selectedProject = detail
                projectMemoryDraft = snapshot.targetContent
                projectMemoryDirty = false
            }
            showToast("Saved project memory for \(slug)", kind: .success)
        } catch {
            showToast("Failed to save project memory: \(error.localizedDescription)", kind: .error)
        }
    }

    public func setThreadProject(conversationId: UInt64, slug: String?) async {
        var fields: [String: AnyCodable] = ["conversation_id": .uint(conversationId)]
        if let slug, !slug.isEmpty {
            fields["project_slug"] = .string(slug)
        }
        do {
            _ = try await bridge.send(command: "set_thread_project", fields: fields)
            selectedProjectSlug = slug
            if var thread = activeThread {
                thread.projectSlug = slug
                activeThread = thread
            }
            showToast(slug.map { "Tagged conversation with project \($0)" } ?? "Cleared project tag", kind: .success)
        } catch {
            showToast("Failed to update conversation project: \(error.localizedDescription)", kind: .error)
        }
    }

    // MARK: - Schedules

    public func loadSchedules() async {
        do {
            let raw = try await bridge.send(command: "load_schedules")
            if let wrapped = raw?["schedules"] {
                schedules = try wrapped.decode([ViewerScheduleSummary].self)
            } else if let raw {
                schedules = try raw.decode([ViewerScheduleSummary].self)
            }
        } catch {
            showToast("Failed to load schedules: \(error.localizedDescription)", kind: .error)
        }
    }

    public func openSchedule(_ target: String) async {
        isLoading = true
        defer { isLoading = false }
        selectedTab = .schedules

        do {
            let detail = try await bridge.send(
                command: "open_schedule",
                fields: ["target": .string(target)],
                as: ViewerScheduleDetail.self
            )
            selectedSchedule = detail
            canvasMode = .scheduleDetail
            updateWindowTitle(detail.summary.title)

            if let latest = detail.latestTurn {
                let synthThread = ViewerThread(
                    id: "schedule-\(detail.summary.id)",
                    title: detail.summary.title,
                    badge: detail.summary.profile,
                    createdAt: latest.createdAt,
                    projectSlug: latest.projectSlug,
                    activeConversationId: nil,
                    dropCapHint: latest.dropCapHint,
                    turns: [latest]
                )
                if let threadVal = try? AnyCodable.fromEncodable(synthThread) {
                    dispatchCanvasEvent("thread_loaded", payload: [
                        "thread": threadVal,
                        "activatedDayPlanDates": .array(bootFlags.activatedDayPlanDates.map(AnyCodable.string)),
                    ])
                }
            }
        } catch {
            showToast("Failed to load schedule `\(target)`: \(error.localizedDescription)", kind: .error)
        }
    }

    public func runScheduleAction(target: String, action: String) async {
        do {
            let res = try await bridge.send(command: "schedule_action", fields: [
                "target": .string(target),
                "action": .string(action),
            ])
            let fallbackMsg: String
            switch action.lowercased() {
            case "pause": fallbackMsg = "Schedule \(target) \(copy.schedules.paused.lowercased())"
            case "resume": fallbackMsg = "Schedule \(target) \(copy.schedules.resumed.lowercased())"
            case "delete": fallbackMsg = "Schedule \(target) \(copy.schedules.deleted.lowercased())"
            case "run": fallbackMsg = "Schedule \(target) started"
            default: fallbackMsg = "Schedule \(target) updated"
            }
            let msg = res?["message"]?.stringValue ?? fallbackMsg
            showToast(msg, kind: .success)
            await loadSchedules()
            if selectedSchedule?.summary.name == target || selectedSchedule.map({ String($0.summary.id) }) == target {
                await openSchedule(target)
            }
        } catch {
            showToast("Schedule action failed: \(error.localizedDescription)", kind: .error)
        }
    }

    // MARK: - Durable Memory

    public func loadMemory() async {
        do {
            let snap = try await bridge.send(command: "load_memory", as: MemorySnapshot.self)
            memorySnapshot = snap
            memoryDraft = snap.targetContent
            memoryDirty = false
        } catch {
            showToast("Failed to load memory: \(error.localizedDescription)", kind: .error)
        }
    }

    public func saveMemory(_ content: String? = nil) async {
        let toSave = content ?? memoryDraft
        do {
            let snap = try await bridge.send(
                command: "save_memory",
                fields: ["content": .string(toSave)],
                as: MemorySnapshot.self
            )
            memorySnapshot = snap
            memoryDraft = snap.targetContent
            memoryDirty = false
            showToast("Memory saved", kind: .success)
        } catch {
            showToast("Failed to save memory: \(error.localizedDescription)", kind: .error)
        }
    }

    // MARK: - Coding Sessions

    public func loadCodingSessions() async {
        do {
            let raw = try await bridge.send(command: "list_coding")
            if let wrapped = raw?["sessions"] {
                codingSessions = try wrapped.decode([CodingSessionItem].self)
            } else if let raw {
                codingSessions = try raw.decode([CodingSessionItem].self)
            }
        } catch {
            showToast("Failed to load coding sessions: \(error.localizedDescription)", kind: .error)
        }
    }

    public func attachCodingInGhostty(sessionId: String) async {
        do {
            _ = try await bridge.send(command: "coding_action", fields: [
                "action": .string("takeover"),
                "id": .string(sessionId),
            ])
            showToast("Opened coding session \(sessionId) in terminal", kind: .success)
            await loadCodingSessions()
        } catch {
            showToast("Failed to attach coding session: \(error.localizedDescription)", kind: .error)
        }
    }

    public func handbackCodingSession(sessionId: String, prompt: String? = nil) async {
        var fields: [String: AnyCodable] = [
            "action": .string("handback"),
            "id": .string(sessionId),
        ]
        if let prompt, !prompt.isEmpty {
            fields["prompt"] = .string(prompt)
        }
        do {
            _ = try await bridge.send(command: "coding_action", fields: fields)
            showToast("Handed coding session \(sessionId) back to \(copy.brand.ai)", kind: .success)
            await loadCodingSessions()
        } catch {
            showToast("Handback failed: \(error.localizedDescription)", kind: .error)
        }
    }

    public func stopCodingSession(sessionId: String) async {
        do {
            _ = try await bridge.send(command: "coding_action", fields: [
                "action": .string("stop"),
                "id": .string(sessionId),
            ])
            showToast("Stopped coding session \(sessionId)", kind: .info)
            await loadCodingSessions()
        } catch {
            showToast("Stop failed: \(error.localizedDescription)", kind: .error)
        }
    }

    // MARK: - Export, reMarkable, Local Images & Status

    public func exportAnswer(format: String, scope: String = "thread") async {
        var fields: [String: AnyCodable] = [
            "format": .string(format),
            "scope": .string(scope),
        ]
        if let thread = activeThread {
            if let tid = selectedTurnId ?? thread.latestTurnId {
                fields["turn_id"] = .uint(tid)
                if let idx = thread.turns.firstIndex(where: { $0.turnId == tid }) {
                    fields["turn_index"] = .int(Int64(idx))
                }
            }
            if !thread.title.isEmpty {
                fields["title"] = .string(thread.title)
            }
            if !thread.turns.isEmpty, let encodedTurns = try? AnyCodable.fromEncodable(thread.turns) {
                fields["turns"] = encodedTurns
            }
        } else if let doc = standaloneMarkdown {
            if !doc.filePath.isEmpty {
                fields["file_path"] = .string(doc.filePath)
            } else if !doc.markdown.isEmpty {
                fields["markdown"] = .string(doc.markdown)
            }
            if !doc.title.isEmpty {
                fields["title"] = .string(doc.title)
            }
        } else if let tid = selectedTurnId {
            fields["turn_id"] = .uint(tid)
        }
        do {
            let result = try await bridge.send(command: "export_answer", fields: fields, as: ExportResult.self)
            if result.ok {
                let label = result.path.map { URL(fileURLWithPath: $0).lastPathComponent } ?? format
                showToast("Exported \(label)", kind: .success)
            } else {
                showToast(result.message ?? "Export failed", kind: .error)
            }
        } catch {
            showToast("Export failed: \(error.localizedDescription)", kind: .error)
        }
    }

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
            dispatchCanvasEvent("remarkable_result", payload: [
                "requestId": .string(requestId),
                "url": .string(url),
                "ok": .bool(ok),
                "message": .string(message),
            ])
            showToast(message, kind: ok ? .success : .error)
        } catch {
            dispatchCanvasEvent("remarkable_result", payload: [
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
            // A turn that no stream here follows ends unnoticed, and stays in the list of the running ones.
            let isTurnOver = !Set(status.activeThreads.map(\.turnId)).isSubset(of: live.activeThreads.map(\.turnId))
            status = live
            if isTurnOver { await loadHistory() }
        } catch {
            status.daemonConnected = false
        }
    }

    // MARK: - Canvas Bridge Dispatch & Incoming WebView Messages

    public func dispatchCanvasEvent(_ type: String, payload: [String: AnyCodable] = [:]) {
        dispatchCanvasEvent(type, payload: payload, place: nil)
    }

    private func dispatchCanvasEvent(_ type: String, payload: [String: AnyCodable], place: ConversationView.Place?) {
        // The rest goes to the embedded canvases, as `CanvasBridgeRouter` has it.
        let isElsewhere = type == "project_hub_loaded" || (type == "thread_loaded" && selectedTab == .schedules)
        if let conversation, !isHandlingBridgeEvent, !isElsewhere {
            conversation.receive(type, payload, stream: nil, place: place ?? Self.place(of: type, payload))
        }
        var merged = payload
        merged["type"] = .string(type)

        if isCanvasReady, let handler = onCanvasEvent {
            let foundationDict = AnyCodable.object(merged).toFoundationObject() as? [String: Any] ?? ["type": type]
            handler(type, foundationDict)
        } else {
            pendingCanvasEvents.append((type: type, payload: merged))
        }
    }

    private static func place(of type: String, _ payload: [String: AnyCodable]) -> ConversationView.Place? {
        guard type == "thread_loaded" else { return nil }
        if let y = payload["scrollY"]?.doubleValue { return .y(y) }
        return payload["activeTurnId"]?.uint64Value.map { .turn($0) }
    }

    public func markCanvasReady() {
        isCanvasReady = true
        flushPendingCanvasEvents()
    }

    public func flushPendingCanvasEvents() {
        guard isCanvasReady, let handler = onCanvasEvent else { return }

        // Always sync theme, palette, and boot flags first on canvas ready
        let initEvents: [(String, [String: AnyCodable])] = [
            ("theme_changed", themeManager.themeChangedPayload()),
            ("palette_changed", themeManager.paletteChangedPayload()),
            ("set_boot_flags", bootFlagsPayload()),
        ]
        for (type, payload) in initEvents {
            let dict = AnyCodable.object(payload).toFoundationObject() as? [String: Any] ?? ["type": type]
            handler(type, dict)
        }

        let queued = pendingCanvasEvents
        pendingCanvasEvents.removeAll()
        for item in queued {
            let dict = AnyCodable.object(item.payload).toFoundationObject() as? [String: Any] ?? ["type": item.type]
            handler(item.type, dict)
        }
    }

    /// What the page of the prompt means differently.
    private func handlePromptMessage(_ type: String, _ payload: AnyCodable) -> Bool {
        var request = OpenRequest()
        switch type {
        case "page_height":
            pageHeight = payload["height"]?.doubleValue ?? 0
            return true
        case "scroll_changed":
            // Where to go on reading is the window's to remember.
            return true
        case "open_project":
            request.project = payload["slug"]?.stringValue
        case "open_schedule":
            request.schedule = payload["target"]?.stringValue
        case "open_history_turn":
            request.turnId = payload["turnId"]?.uint64Value ?? payload["turn_id"]?.uint64Value
        default:
            return false
        }
        if request.hasExplicitDestination { onOpenInWindow?(request) }
        return true
    }

    public func handleCanvasMessage(_ msg: [String: Any]) {
        guard let msgType = msg["type"] as? String else { return }
        let anyPayload = AnyCodable.from(foundationObject: msg)
        if isPrompt, handlePromptMessage(msgType, anyPayload) { return }

        switch msgType {
        case "canvas_ready":
            markCanvasReady()

        case "copy":
            let text = anyPayload["text"]?.stringValue ?? ""
            guard !text.isEmpty else { return }
            let pb = NSPasteboard.general
            pb.clearContents()
            pb.setString(text, forType: .string)
            let silent = anyPayload["silent"]?.boolValue ?? false
            if !silent {
                let label = anyPayload["label"]?.stringValue ?? "Copied to clipboard"
                showToast(label.isEmpty ? "Copied to clipboard" : label, kind: .success)
            }

        case "run_code":
            let code = anyPayload["code"]?.stringValue ?? ""
            let lang = anyPayload["lang"]?.stringValue ?? "sh"
            let codeIndex = anyPayload["codeIndex"]?.intValue ?? anyPayload["code_index"]?.intValue
            let turnId = anyPayload["turnId"]?.uint64Value ?? anyPayload["turn_id"]?.uint64Value
            let blockId = anyPayload["blockId"]?.stringValue ?? anyPayload["block_id"]?.stringValue
            Task {
                await self.runCode(code: code, lang: lang, codeIndex: codeIndex, turnId: turnId, blockId: blockId)
            }

        case "send_prompt":
            let prompt = anyPayload["prompt"]?.stringValue ?? ""
            let profile = anyPayload["profile"]?.stringValue
            let hidePrompt = anyPayload["hidePrompt"]?.boolValue ?? anyPayload["hide_prompt"]?.boolValue ?? false
            let interrupt = anyPayload["interrupt"]?.boolValue ?? false
            let newConv = anyPayload["new"]?.boolValue ?? false
            let replyTo = anyPayload["replyTo"]?.uint64Value
                ?? anyPayload["reply_to"]?.uint64Value
                ?? lastTurnId
            let project = anyPayload["project"]?.stringValue
                ?? anyPayload["projectSlug"]?.stringValue
                ?? anyPayload["project_slug"]?.stringValue
            Task {
                await self.sendPromptText(
                    prompt,
                    profile: profile,
                    projectSlug: project,
                    replyTo: newConv ? nil : replyTo,
                    interrupt: interrupt,
                    newConversation: newConv,
                    hidePrompt: hidePrompt
                )
            }

        case "answer_question":
            let convId = anyPayload["conversationId"]?.uint64Value
                ?? anyPayload["conversation_id"]?.uint64Value
                ?? activeConversationId
                ?? activeThread?.primaryConversationId
            let answer = anyPayload["answer"]?.stringValue ?? ""
            if let convId, !answer.isEmpty {
                Task { await self.answerQuestion(conversationId: convId, answer: answer) }
            }

        case "open_project":
            if let slug = anyPayload["slug"]?.stringValue, !slug.isEmpty {
                Task { await self.openProject(slug) }
            }

        case "open_schedule":
            if let target = anyPayload["target"]?.stringValue, !target.isEmpty {
                Task { await self.openSchedule(target) }
            }

        case "focus_composer":
            let hint = anyPayload["hint"]?.stringValue
            triggerComposerFocus(hint: hint)

        case "send_to_remarkable":
            let url = anyPayload["url"]?.stringValue ?? ""
            let title = anyPayload["title"]?.stringValue ?? ""
            let requestId = anyPayload["requestId"]?.stringValue
                ?? anyPayload["request_id"]?.stringValue
                ?? UUID().uuidString
            if !url.isEmpty {
                Task { await self.sendToRemarkable(url: url, title: title, requestId: requestId) }
            }

        case "widget_action":
            let kind = anyPayload["widgetKind"]?.stringValue
                ?? anyPayload["widget_kind"]?.stringValue
                ?? anyPayload["widget"]?.stringValue
                ?? ""
            let action = anyPayload["action"]?.stringValue ?? ""
            Task { await self.handleWidgetAction(widgetKind: kind, action: action, payload: anyPayload["payload"]) }

        case "widget_error":
            let message = anyPayload["message"]?.stringValue ?? "Widget error"
            showToast("Widget error: \(message)", kind: .error)

        case "open_history_turn":
            if let tid = anyPayload["turnId"]?.uint64Value ?? anyPayload["turn_id"]?.uint64Value {
                Task { await self.selectTurn(tid) }
            }

        case "search_history":
            let query = anyPayload["query"]?.stringValue ?? ""
            Task { await self.loadHistory(query: query) }

        case "open_obsidian_note":
            if let relPath = anyPayload["relPath"]?.stringValue ?? anyPayload["rel_path"]?.stringValue ?? anyPayload["path"]?.stringValue,
               !relPath.isEmpty
            {
                Task {
                    do {
                        _ = try await self.bridge.send(command: "open_obsidian_note", fields: ["path": .string(relPath)])
                    } catch {
                        self.showToast("Failed to open Obsidian note: \(error.localizedDescription)", kind: .error)
                    }
                }
            }

        case "save_vault":
            let markdown = anyPayload["markdown"]?.stringValue ?? anyPayload["content"]?.stringValue ?? ""
            let mode = anyPayload["mode"]?.stringValue ?? "append"
            let title = anyPayload["title"]?.stringValue ?? ""
            Task {
                do {
                    _ = try await self.bridge.send(command: "save_to_vault", fields: [
                        "content": .string(markdown),
                        "mode": .string(mode),
                        "title": .string(title),
                    ])
                    self.showToast("Saved to Obsidian vault", kind: .success)
                } catch {
                    self.showToast("Failed to save to vault: \(error.localizedDescription)", kind: .error)
                }
            }

        case "save_skill_template":
            let skillName = anyPayload["skillName"]?.stringValue ?? anyPayload["skill_name"]?.stringValue ?? ""
            let skillMarkdown = anyPayload["skillMarkdown"]?.stringValue ?? anyPayload["skill_markdown"]?.stringValue ?? ""
            let templateHtml = anyPayload["templateHtml"]?.stringValue ?? anyPayload["template_html"]?.stringValue ?? ""
            Task {
                do {
                    _ = try await self.bridge.send(command: "save_skill_template", fields: [
                        "skill_name": .string(skillName),
                        "skill_markdown": .string(skillMarkdown),
                        "template_html": .string(templateHtml),
                    ])
                    self.showToast("Saved skill template \(skillName)", kind: .success)
                } catch {
                    self.showToast("Failed to save skill template: \(error.localizedDescription)", kind: .error)
                }
            }

        case "export_answer":
            let format = anyPayload["format"]?.stringValue ?? "markdown"
            let scope = anyPayload["scope"]?.stringValue ?? "thread"
            Task { await self.exportAnswer(format: format, scope: scope) }

        case "coding_takeover":
            if let id = anyPayload["id"]?.stringValue, !id.isEmpty {
                Task { await self.attachCodingInGhostty(sessionId: id) }
            }

        case "coding_handback":
            if let id = anyPayload["id"]?.stringValue, !id.isEmpty {
                let prompt = anyPayload["prompt"]?.stringValue
                Task { await self.handbackCodingSession(sessionId: id, prompt: prompt) }
            }

        case "scroll_changed":
            if !showsNativeConversation, let y = anyPayload["scrollY"]?.doubleValue ?? anyPayload["scroll_y"]?.doubleValue {
                lastScrollY = max(0, y)
                scheduleResumeStateSave()
            }

        case "editable_focus_changed":
            let focused = anyPayload["focused"]?.boolValue
                ?? anyPayload["isFocused"]?.boolValue
                ?? anyPayload["is_focused"]?.boolValue
                ?? false
            isWebViewInputFocused = focused

        case "copy_latest_fallback":
            let plain = anyPayload["plain"]?.boolValue ?? false
            copyLatestAnswer(plain: plain)

        case "toggle_turn_info":
            toggleTurnInfo()

        case "toggle_drop_cap":
            toggleDropCap()

        case "close":
            onWindowCommand?(.hide)

        default:
            break
        }
    }

    // MARK: - Keyboard Shortcut Actions (Vim Normal Mode & Sidebar Navigation)

    /// Copy active thread / turn reference (`#<id>`) to the system clipboard (`#` shortcut).
    public func copyActiveThreadId() {
        let targetId = selectedTurnId
            ?? activeThread?.latestTurnId
            ?? activeThread?.primaryConversationId
            ?? activeConversationId

        guard let targetId else {
            showToast("No active conversation ID", kind: .info)
            return
        }

        let formatted = "#\(targetId)"
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(formatted, forType: .string)
        showToast("Copied \(formatted)", kind: .success)
    }

    /// Copy the latest rendered answer (or standalone markdown) as Markdown (`y`) or plain text (`Y`).
    public func copyLatestAnswer(plain: Bool) {
        guard let (markdown, _) = latestAnswerMarkdownAndTitle() else {
            showToast("Nothing to copy", kind: .info)
            return
        }
        let textToCopy = plain ? Self.markdownToPlainText(markdown) : markdown
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(textToCopy, forType: .string)
        showToast(plain ? "Copied answer as plain text" : "Copied answer as Markdown", kind: .success)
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
        syncBootFlagsToCanvas()
        dispatchCanvasEvent("toggle_turn_info", payload: [
            "showTurnInfo": .bool(bootFlags.showTurnInfo),
        ])
        showToast(bootFlags.showTurnInfo ? "Turn info shown" : "Turn info hidden", kind: .info)
    }

    /// Toggle editorial drop caps (`D` shortcut).
    public func toggleDropCap() {
        bootFlags.dropCap.toggle()
        syncBootFlagsToCanvas()
        dispatchCanvasEvent("toggle_drop_cap", payload: [
            "dropCap": .bool(bootFlags.dropCap),
        ])
        showToast(bootFlags.dropCap ? "Drop caps enabled" : "Drop caps disabled", kind: .info)
    }

    /// Total selectable rows in the given sidebar tab (defaults to `selectedTab`).
    public func sidebarItemCount(for tab: SidebarTab? = nil) -> Int {
        switch tab ?? selectedTab {
        case .threads:
            return historyFeed.activeThreads.count + historyFeed.items.count
        case .projects:
            return projects.count
        case .schedules:
            return schedules.count
        case .coding:
            return codingSessions.count
        case .memory:
            return 0
        }
    }

    /// Move keyboard highlight inside the open sidebar list (`j`/`k`/`↓`/`↑`/`Ctrl+n`/`Ctrl+p`).
    public func moveSidebarSelection(delta: Int) {
        let count = sidebarItemCount()
        guard count > 0 else {
            sidebarSelectionIndex = 0
            return
        }
        let clamped = max(0, min(count - 1, sidebarSelectionIndex + delta))
        sidebarSelectionIndex = clamped
    }

    /// Open the item currently highlighted by `sidebarSelectionIndex` (`Enter` in sidebar).
    public func activateSidebarSelection() async {
        let count = sidebarItemCount()
        guard count > 0 else {
            if selectedTab == .memory {
                await loadMemory()
            }
            return
        }
        let idx = max(0, min(count - 1, sidebarSelectionIndex))
        sidebarSelectionIndex = idx

        switch selectedTab {
        case .threads:
            let activeCount = historyFeed.activeThreads.count
            if idx < activeCount {
                await selectTurn(historyFeed.activeThreads[idx].turnId)
            } else {
                let itemIdx = idx - activeCount
                if itemIdx >= 0 && itemIdx < historyFeed.items.count {
                    await selectTurn(historyFeed.items[itemIdx].turnId)
                }
            }

        case .projects:
            let project = projects[idx]
            await openProject(project.summary.slug)

        case .schedules:
            let schedule = schedules[idx]
            await openSchedule(schedule.name)

        case .coding:
            let session = codingSessions[idx]
            await attachCodingInGhostty(sessionId: session.id)

        case .memory:
            await loadMemory()
        }
    }

    /// Save durable Memory or active Project Memory (`⌘S` / `Ctrl+s`).
    public func triggerSaveActiveMemory() async {
        switch selectedTab {
        case .memory:
            await saveMemory()

        case .projects:
            if let slug = selectedProject?.summary.slug, projectMemoryDirty {
                await saveProjectMemory(slug: slug, content: projectMemoryDraft)
            }
            saveActiveMemoryTrigger += 1

        default:
            if canvasMode == .memoryEditor {
                await saveMemory()
            }
        }
    }

    private func latestAnswerMarkdownAndTitle() -> (markdown: String, title: String)? {
        if let thread = activeThread {
            if let turn = thread.turns.reversed().first(where: {
                !$0.markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            }) {
                let title = thread.title.trimmingCharacters(in: .whitespacesAndNewlines)
                return (turn.markdown, title.isEmpty ? copy.brand.app : title)
            }
        }
        if let doc = standaloneMarkdown {
            let trimmed = doc.markdown.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                let title = doc.title.trimmingCharacters(in: .whitespacesAndNewlines)
                return (doc.markdown, title.isEmpty ? "Document" : title)
            }
        }
        if let schedule = selectedSchedule, let turn = schedule.latestTurn {
            let trimmed = turn.markdown.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                return (turn.markdown, schedule.summary.title)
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
        switch event {
        case "stream_snapshot":
            isAwaitingAnswer = payload["pendingQuestion"]?.objectValue != nil
        case "stream_question":
            isAwaitingAnswer = true
        case "stream_progress":
            // The daemon repeats the step that it is at.
            let step = payload["status"]?.stringValue
            if step != lastStep { stepCount += 1 }
            lastStep = step
        case "stream_start", "stream_question_cleared", "stream_chunk", "stream_reset",
             "stream_done", "stream_error", "stream_attach_ended":
            isAwaitingAnswer = false
        default:
            break
        }
    }

    func handleBridgeEvent(_ ev: BridgeEvent) {
        let payloadDict = ev.data?.objectValue ?? [:]
        guard ev.bridge == 0 || ev.bridge >= bridgeNumber else { return }
        if let sid = ev.streamId {
            let begins = ["stream_start", "stream_snapshot"].contains(ev.event)
            if begins { streamsBegun.insert(sid) }
            // The first event can come before the reply that names the stream.
            if leavesNextStream, sid != activeStreamId {
                leavesNextStream = false
                streamsLeft.insert(sid)
            }
            if streamsLeft.contains(sid) {
                if ev.event == "stream_start" {
                    letGo(ofStream: sid)
                } else if ev.event == "stream_error" {
                    reportLost(payloadDict["message"]?.stringValue ?? "")
                }
                return
            }
            // A turn that was asked for on a page before this one, and begins only now.
            if begins, sid != activeStreamId, !streamsHere.contains(sid), !isOnPage(
                payloadDict["conversationId"]?.uint64Value ?? payloadDict["conversation_id"]?.uint64Value,
                payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value
            ) {
                streamsElsewhere.insert(sid)
            }
            if streamsElsewhere.contains(sid) {
                if begins { letGo(ofStream: sid) }
                guard ["stream_done", "stream_error", "stream_attach_ended", "stream_taken"].contains(ev.event) else { return }
                Task {
                    await self.refreshStatus()
                    await self.loadHistory(query: self.recallQuery)
                }
                return
            }
        }
        noteProgress(of: ev.event, payload: payloadDict)
        isHandlingBridgeEvent = true
        defer { isHandlingBridgeEvent = false }
        conversation?.receive(ev.event, payloadDict, stream: ev.streamId.flatMap(UInt64.init))

        switch ev.event {
        case "stream_snapshot":
            isStreaming = true
            if let sid = ev.streamId { activeStreamId = sid }
            if let cid = payloadDict["conversationId"]?.uint64Value ?? payloadDict["conversation_id"]?.uint64Value {
                activeConversationId = cid
            }
            if let tid = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value {
                streamingTurnId = tid
            }
            dispatchCanvasEvent("stream_snapshot", payload: payloadDict)
            stopIfAsked()

        case "stream_start":
            isStreaming = true
            if let sid = ev.streamId { activeStreamId = sid }
            if let cid = payloadDict["conversationId"]?.uint64Value ?? payloadDict["conversation_id"]?.uint64Value {
                activeConversationId = cid
            }
            if let tid = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value ?? payloadDict["id"]?.uint64Value {
                streamingTurnId = tid
                selectedTurnId = tid
            }
            dispatchCanvasEvent("stream_start", payload: payloadDict)
            stopIfAsked()

        case "stream_progress",
             "stream_status_note",
             "stream_question",
             "stream_question_cleared",
             "stream_inbox_queued",
             "stream_chunk",
             "stream_widget",
             "stream_reset",
             "code_run_started",
             "code_run_finished":
            dispatchCanvasEvent(ev.event, payload: payloadDict)

        case "remarkable_result":
            dispatchCanvasEvent("remarkable_result", payload: payloadDict)
            if let msg = payloadDict["message"]?.stringValue, !msg.isEmpty {
                let ok = payloadDict["ok"]?.boolValue ?? true
                showToast(msg, kind: ok ? .success : .error)
            }

        case "widget_ack":
            if let dates = (payloadDict["activatedDayPlanDates"] ?? payloadDict["activated_day_plan_dates"])?.arrayValue {
                let parsed = dates.compactMap(\.stringValue)
                if !parsed.isEmpty {
                    bootFlags.activatedDayPlanDates = Array(Set(bootFlags.activatedDayPlanDates + parsed)).sorted()
                }
            }
            dispatchCanvasEvent("widget_ack", payload: payloadDict)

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
            isStreaming = false
            activeStreamId = nil
            queuedPrompts = []
            if let tid = payloadDict["turnId"]?.uint64Value ?? payloadDict["turn_id"]?.uint64Value ?? payloadDict["id"]?.uint64Value {
                selectedTurnId = tid
                streamingTurnId = nil
            }
            if let dates = (payloadDict["activatedDayPlanDates"] ?? payloadDict["activated_day_plan_dates"])?.arrayValue {
                let parsed = dates.compactMap(\.stringValue)
                if !parsed.isEmpty {
                    bootFlags.activatedDayPlanDates = Array(Set(bootFlags.activatedDayPlanDates + parsed)).sorted()
                }
            }
            dispatchCanvasEvent("stream_done", payload: payloadDict)
            Task {
                await self.refreshStatus()
                await self.loadHistory(query: self.recallQuery)
            }

        case "stream_error":
            // Steering cancels a turn that another one has already replaced.
            if let sid = ev.streamId, let current = activeStreamId, sid != current {
                dispatchCanvasEvent("stream_error", payload: payloadDict)
                return
            }
            isStreaming = false
            activeStreamId = nil
            queuedPrompts = []
            dispatchCanvasEvent("stream_error", payload: payloadDict)
            if let message = payloadDict["message"]?.stringValue, !message.isEmpty {
                showToast(message, kind: message.hasPrefix("Request cancelled") ? .info : .error)
            }
            Task { await self.refreshStatus() }

        case "stream_taken":
            // A running turn took the prompt in, and answers it on its own stream.
            guard let sid = ev.streamId, sid == activeStreamId,
                  let turn = payloadDict["takenBy"]?.uint64Value
            else { break }
            activeStreamId = nil
            isStreaming = false
            if let conversation, conversation.isShownNatively {
                // It has the turn's stream, or attaches to it. The page may be another by now.
                activeStreamId = conversation.liveStream.map(String.init)
                isStreaming = activeStreamId != nil
            } else if selectedTab != .threads {
                takenWhileAway = turn
            } else if canvasMode != .markdown {
                Task { await self.selectTurn(turn) }
            }

        case "stream_attach_ended":
            isStreaming = false
            activeStreamId = nil
            dispatchCanvasEvent("stream_attach_ended", payload: payloadDict)
            Task {
                await self.refreshStatus()
                await self.loadHistory(query: self.recallQuery)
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

    private func updateWindowTitle(_ subtitle: String) {
        let title = copy.windowTitle(subtitle)
        windowTitle = title
        onWindowCommand?(.setTitle(title))
    }

    private func syncBootFlagsToCanvas() {
        syncNativeLook()
        dispatchCanvasEvent("set_boot_flags", payload: bootFlagsPayload())
    }

    private func bootFlagsPayload() -> [String: AnyCodable] {
        [
            "remarkableAvailable": .bool(bootFlags.remarkableAvailable),
            "remarkableDir": .string(bootFlags.remarkableDir),
            "todayJournalPath": .string(bootFlags.todayJournalPath),
            "activatedDayPlanDates": .array(bootFlags.activatedDayPlanDates.map(AnyCodable.string)),
            "dropCap": .bool(bootFlags.dropCap),
            "showTurnInfo": .bool(bootFlags.showTurnInfo),
        ]
    }

    private func scheduleResumeStateSave() {
        scrollSaveTask?.cancel()
        scrollSaveTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(800))
            guard !Task.isCancelled, let self else { return }

            let mode: String
            switch self.canvasMode {
            case .projectHub: mode = "project_detail"
            case .scheduleDetail: mode = "schedule_inspector"
            default: mode = "thread"
            }

            let native = mode == "thread" && self.showsNativeConversation ? self.conversation?.view.readingPlace : nil
            if self.conversation != nil { NativeConversation.save(native, openedBy: self.selectedTurnId) }
            var fields: [String: AnyCodable] = [
                "view_mode": .string(mode),
                // The canvas has other heights.
                "scroll_y": .double(native == nil ? self.lastScrollY : 0),
            ]
            if let tid = self.selectedTurnId {
                fields["turn_id"] = .uint(tid)
            }
            if let file = self.standaloneMarkdown?.filePath {
                fields["file"] = .string(file)
            }
            if let slug = self.selectedProject?.summary.slug {
                fields["project_slug"] = .string(slug)
            }
            if let sched = self.selectedSchedule?.summary.name {
                fields["schedule_target"] = .string(sched)
            }
            _ = try? await self.bridge.send(command: "save_view_state", fields: fields)
        }
    }

    /// Embedded mirror of Rust `viewer_core::START_BRIDGE_JS` used if the WebView loads
    /// before `boot` returns `startBridgeJs`.
    private static let fallbackStartBridgeJsTemplate = #"""
    (() => {
      if (window.heyComputer) return;
      const IPC_TOKEN = "__HC_IPC_TOKEN__";
      const hcHandler = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.hc;
      const listeners = new Set();
      function post(payload) {
        try {
          const obj = typeof payload === "string" ? JSON.parse(payload) : payload;
          if (hcHandler && typeof hcHandler.postMessage === "function") {
            hcHandler.postMessage(JSON.stringify({ token: IPC_TOKEN, payload: obj }));
          }
        } catch (err) {
          console.error("[hc-bridge] post failed", err);
        }
      }
      function dispatchFromHost(msg) {
        for (const fn of Array.from(listeners)) {
          try { fn(msg); } catch (err) { console.error("[hc-bridge] listener error", err); }
        }
        window.dispatchEvent(new CustomEvent("hc:message", { detail: msg }));
      }
      window.__hcDispatch = dispatchFromHost;
      window.heyComputer = {
        post,
        onMessage(fn) {
          if (typeof fn === "function") listeners.add(fn);
          return () => listeners.delete(fn);
        },
        subscribe(fn) { return this.onMessage(fn); },
        copy(t, label) {
          if (t && typeof t === "object") post({ type: "copy", ...t });
          else post({ type: "copy", text: String(t ?? ""), label: label || "" });
        },
        runCode(id, lang, code) {
          if (id && typeof id === "object") post({ type: "run_code", ...id });
          else post({ type: "run_code", id: String(id ?? "0"), lang: String(lang || "sh"), code: String(code ?? "") });
        },
        sendPrompt(prompt, context) {
          if (prompt && typeof prompt === "object") post({ type: "send_prompt", ...prompt });
          else if (context && typeof context === "object") post({ type: "send_prompt", prompt: String(prompt ?? ""), ...context });
          else post({ type: "send_prompt", prompt: String(prompt ?? "") });
        },
        openProject(slug) {
          if (slug && typeof slug === "object") post({ type: "open_project", ...slug });
          else post({ type: "open_project", slug: String(slug ?? "") });
        },
        openSchedule(target) { post({ type: "open_schedule", target: String(target ?? "") }); },
        sendToRemarkable(opts) { if (opts && typeof opts === "object") post({ type: "send_to_remarkable", ...opts }); },
        widgetAction(widget, actionOrPayload, payload) {
          if (widget && typeof widget === "object") post({ type: "widget_action", ...widget });
          else if (actionOrPayload && typeof actionOrPayload === "object") post({ type: "widget_action", widgetKind: String(widget ?? ""), ...actionOrPayload });
          else post({ type: "widget_action", widgetKind: String(widget ?? ""), action: String(actionOrPayload ?? ""), payload: payload ?? null });
        },
        closeWindow() { post({ type: "close" }); },
      };
      window.sendPrompt = (prompt, context) => window.heyComputer.sendPrompt(prompt, context);
    })();
    """#
}
