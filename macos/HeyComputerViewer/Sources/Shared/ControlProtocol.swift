import Darwin
import Foundation

public enum ControlSocketError: Error, LocalizedError, Equatable, Sendable {
    case unsafeRuntimeDirectory(String)
    case unsafeSocketPath(String)
    case createDirectoryFailed(path: String, errno: Int32)
    case invalidControlFrame(String)

    public var errorDescription: String? {
        switch self {
        case .unsafeRuntimeDirectory(let path):
            return "Refusing unsafe Hey Computer control directory: \(path)"
        case .unsafeSocketPath(let path):
            return "Refusing unsafe Hey Computer control socket: \(path)"
        case .createDirectoryFailed(let path, let code):
            return "Failed to create Hey Computer control directory \(path) (errno \(code))"
        case .invalidControlFrame(let message):
            return "Invalid Hey Computer control frame: \(message)"
        }
    }
}

public enum ControlProtocol {
    public static let maxReplyLineBytes = 64 * 1024
    public static let maxRequestLineBytes = 64 * 1024

    /// Resolve the runtime directory matching Rust `ipc::runtime_dir()`:
    /// 1. `$XDG_RUNTIME_DIR` if non-empty
    /// 2. `/tmp/hey-computer-<euid>` (verified `0700`, owned by `euid`, non-symlink)
    public static func runtimeDirectory(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        uid: uid_t = geteuid(),
        createIfNeeded: Bool = false
    ) throws -> URL {
        if let rawXdg = environment["XDG_RUNTIME_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawXdg.isEmpty
        {
            let url = URL(fileURLWithPath: rawXdg, isDirectory: true)
            if createIfNeeded {
                try ensurePrivateDirectory(at: url.path, uid: uid)
            }
            return url
        }

        let fallbackPath = "/tmp/hey-computer-\(uid)"
        if createIfNeeded {
            try ensurePrivateDirectory(at: fallbackPath, uid: uid)
        }
        return URL(fileURLWithPath: fallbackPath, isDirectory: true)
    }

    /// Resolve `<runtime_dir>/viewer.sock`.
    public static func socketPath(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        uid: uid_t = geteuid(),
        createParentIfNeeded: Bool = false
    ) throws -> String {
        let dir = try runtimeDirectory(
            environment: environment,
            uid: uid,
            createIfNeeded: createParentIfNeeded
        )
        return dir.appendingPathComponent("viewer.sock", isDirectory: false).path
    }

    /// Create `path` with mode `0700` if absent, then verify via `lstat` that it
    /// is a regular directory (not a symlink), owned by `uid`, with no group/other bits.
    public static func ensurePrivateDirectory(at path: String, uid: uid_t = geteuid()) throws {
        if mkdir(path, 0o700) != 0 && errno != EEXIST {
            throw ControlSocketError.createDirectoryFailed(path: path, errno: errno)
        }
        try validatePrivateDirectory(at: path, uid: uid)
    }

    /// Verify via `lstat` that `path` is a real directory owned by `uid` with `(mode & 0o077) == 0`.
    public static func validatePrivateDirectory(at path: String, uid: uid_t = geteuid()) throws {
        var st = stat()
        guard lstat(path, &st) == 0 else {
            throw ControlSocketError.unsafeRuntimeDirectory(path)
        }
        let fileType = st.st_mode & S_IFMT
        let isDir = fileType == S_IFDIR
        let isPrivate = (st.st_mode & 0o077) == 0
        guard isDir, st.st_uid == uid, isPrivate else {
            throw ControlSocketError.unsafeRuntimeDirectory(path)
        }
    }

    /// Verify both parent directory (`0700`) and existing Unix domain socket (`0600`)
    /// at `path` are non-symlinks owned by `uid` with no group/other permission bits.
    public static func validateExistingSocket(at path: String, uid: uid_t = geteuid()) throws {
        let url = URL(fileURLWithPath: path)
        let parentPath = url.deletingLastPathComponent().path
        try validatePrivateDirectory(at: parentPath, uid: uid)

        var st = stat()
        guard lstat(path, &st) == 0 else {
            throw ControlSocketError.unsafeSocketPath(path)
        }
        let fileType = st.st_mode & S_IFMT
        let isPrivate = (st.st_mode & 0o077) == 0
        guard fileType == S_IFSOCK, st.st_uid == uid, isPrivate else {
            throw ControlSocketError.unsafeSocketPath(path)
        }
    }

    public static func encodeLine<T: Encodable>(_ value: T) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.withoutEscapingSlashes]
        var data = try encoder.encode(value)
        data.append(0x0A)
        return data
    }

    public static func decodeRequest(from data: Data) throws -> ControlRequest {
        try JSONDecoder().decode(ControlRequest.self, from: data)
    }

    public static func decodeReply(from data: Data) throws -> ControlReply {
        try JSONDecoder().decode(ControlReply.self, from: data)
    }

    /// Parse a numeric turn target (`"42"` or `"#42"`) into a positive turn ID.
    public static func parseNumericTurnArg(_ raw: String) -> UInt64? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let digits = trimmed.hasPrefix("#") ? String(trimmed.dropFirst()) : trimmed
        guard !digits.isEmpty, digits.allSatisfy({ $0.isASCII && $0.isNumber }),
              let id = UInt64(digits), id > 0
        else {
            return nil
        }
        return id
    }

    /// Extract `<id>` from `answer-<timestamp_ms>-<id>.md` filenames.
    public static func parseAnswerFilenameTurnId(_ path: String) -> UInt64? {
        let name = URL(fileURLWithPath: path).lastPathComponent
        guard name.hasPrefix("answer-"), name.hasSuffix(".md") else {
            return nil
        }
        let inner = String(name.dropFirst("answer-".count).dropLast(".md".count))
        let parts = inner.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        guard parts.count == 2 else { return nil }
        let msPart = parts[0]
        let idPart = parts[1]
        guard !msPart.isEmpty, !idPart.isEmpty,
              msPart.allSatisfy({ $0.isASCII && $0.isNumber }),
              idPart.allSatisfy({ $0.isASCII && $0.isNumber }),
              UInt64(msPart) != nil,
              let id = UInt64(idPart), id > 0
        else {
            return nil
        }
        return id
    }
}

/// What a request from the floating prompt is about, given by the program that opens it.
public struct AskContext: Codable, Equatable, Sendable {
    /// Paths of files. The app copies them, so they need not outlive the request.
    public var attachments: [String]
    /// A turn or conversation to go on with. Without one, a prompt with attachments starts a new one.
    public var replyTo: UInt64?
    /// Interrupt what `replyTo` is doing, instead of waiting for it.
    public var steer: Bool
    public var placeholder: String?
    /// Sent if nothing is typed
    public var defaultPrompt: String?
    /// Says what that is
    public var hint: String?

    public init(
        attachments: [String] = [], replyTo: UInt64? = nil, steer: Bool = false,
        placeholder: String? = nil, defaultPrompt: String? = nil, hint: String? = nil
    ) {
        self.attachments = attachments
        self.replyTo = replyTo
        self.steer = steer
        self.placeholder = placeholder
        self.defaultPrompt = defaultPrompt
        self.hint = hint
    }
}

public struct OpenRequest: Codable, Equatable, Sendable {
    public var turnId: UInt64?
    public var file: String?
    public var schedule: String?
    public var schedules: Bool
    public var project: String?
    public var projects: Bool
    public var history: Bool
    public var recall: String?
    public var resume: Bool
    public var memory: Bool
    public var newThread: Bool
    public var focusComposer: Bool
    public var toggle: Bool
    public var dropCap: Bool
    public var background: Bool
    /// Show the floating prompt instead of the window.
    public var ask: Bool
    /// Like the paths below, never from a URL: it can name files and send a prompt with one key.
    public var askContext: AskContext?
    public var config: String?
    public var socket: String?
    public var stateDir: String?

    public init(
        turnId: UInt64? = nil,
        file: String? = nil,
        schedule: String? = nil,
        schedules: Bool = false,
        project: String? = nil,
        projects: Bool = false,
        history: Bool = false,
        recall: String? = nil,
        resume: Bool = false,
        memory: Bool = false,
        newThread: Bool = false,
        focusComposer: Bool = false,
        toggle: Bool = false,
        dropCap: Bool = false,
        background: Bool = false,
        ask: Bool = false,
        askContext: AskContext? = nil,
        config: String? = nil,
        socket: String? = nil,
        stateDir: String? = nil
    ) {
        self.turnId = turnId
        self.file = file
        self.schedule = schedule
        self.schedules = schedules
        self.project = project
        self.projects = projects
        self.history = history
        self.recall = recall
        self.resume = resume
        self.memory = memory
        self.newThread = newThread
        self.focusComposer = focusComposer
        self.toggle = toggle
        self.dropCap = dropCap
        self.background = background
        self.ask = ask
        self.askContext = askContext
        self.config = config
        self.socket = socket
        self.stateDir = stateDir
    }

    public enum CodingKeys: String, CodingKey {
        case turnId = "turn_id"
        case file
        case schedule
        case schedules
        case project
        case projects
        case history
        case recall
        case resume
        case memory
        case newThread = "new_thread"
        case focusComposer = "focus_composer"
        case toggle
        case dropCap = "drop_cap"
        case background
        case ask
        case askContext = "ask_context"
        case config
        case socket
        case stateDir = "state_dir"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.turnId = try c.decodeIfPresent(UInt64.self, forKey: .turnId)
        self.file = try c.decodeIfPresent(String.self, forKey: .file)
        self.schedule = try c.decodeIfPresent(String.self, forKey: .schedule)
        self.schedules = try c.decodeIfPresent(Bool.self, forKey: .schedules) ?? false
        self.project = try c.decodeIfPresent(String.self, forKey: .project)
        self.projects = try c.decodeIfPresent(Bool.self, forKey: .projects) ?? false
        self.history = try c.decodeIfPresent(Bool.self, forKey: .history) ?? false
        self.recall = try c.decodeIfPresent(String.self, forKey: .recall)
        self.resume = try c.decodeIfPresent(Bool.self, forKey: .resume) ?? false
        self.memory = try c.decodeIfPresent(Bool.self, forKey: .memory) ?? false
        self.newThread = try c.decodeIfPresent(Bool.self, forKey: .newThread) ?? false
        self.focusComposer = try c.decodeIfPresent(Bool.self, forKey: .focusComposer) ?? false
        self.toggle = try c.decodeIfPresent(Bool.self, forKey: .toggle) ?? false
        self.dropCap = try c.decodeIfPresent(Bool.self, forKey: .dropCap) ?? false
        self.background = try c.decodeIfPresent(Bool.self, forKey: .background) ?? false
        self.ask = try c.decodeIfPresent(Bool.self, forKey: .ask) ?? false
        self.askContext = try c.decodeIfPresent(AskContext.self, forKey: .askContext)
        self.config = try c.decodeIfPresent(String.self, forKey: .config)
        self.socket = try c.decodeIfPresent(String.self, forKey: .socket)
        self.stateDir = try c.decodeIfPresent(String.self, forKey: .stateDir)
    }

    /// True if no explicit destination target was specified (e.g. plain open/toggle).
    public var hasExplicitDestination: Bool {
        turnId != nil
            || (file?.isEmpty == false)
            || (schedule?.isEmpty == false)
            || schedules
            || (project?.isEmpty == false)
            || projects
            || history
            || (recall?.isEmpty == false)
            || resume
            || memory
            || newThread
    }

    /// Parse a `hey-computer://...` deep link URL into an `OpenRequest`.
    ///
    /// Security: external URLs are untrusted input and must NEVER override
    /// `config`, `socket`, `stateDir`, or local `file` paths. Those parameters
    /// are accepted strictly via authenticated local `viewer.sock` / CLI requests.
    public static func from(url: URL) -> OpenRequest? {
        guard url.scheme?.lowercased() == "hey-computer" else {
            return nil
        }

        let components = URLComponents(url: url, resolvingAgainstBaseURL: false)
        let queryItems = components?.queryItems ?? []

        func queryValue(_ names: String...) -> String? {
            for name in names {
                if let item = queryItems.first(where: { $0.name.lowercased() == name.lowercased() }),
                   let val = item.value?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !val.isEmpty
                {
                    return val
                }
            }
            return nil
        }

        func queryBool(_ names: String...) -> Bool {
            for name in names {
                if let item = queryItems.first(where: { $0.name.lowercased() == name.lowercased() }) {
                    guard let val = item.value?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                          !val.isEmpty
                    else {
                        return true
                    }
                    return val == "1" || val == "true" || val == "yes" || val == "on"
                }
            }
            return false
        }

        var req = OpenRequest()
        let host = (components?.host ?? url.host ?? "").lowercased()
        let pathParts = url.pathComponents.filter { $0 != "/" }

        switch host {
        case "", "open":
            if let rawTurn = queryValue("turn_id", "turnId", "turn", "id"),
               let parsed = ControlProtocol.parseNumericTurnArg(rawTurn)
            {
                req.turnId = parsed
            }
            req.schedule = queryValue("schedule")
            req.schedules = queryBool("schedules")
            req.project = queryValue("project", "slug")
            req.projects = queryBool("projects")
            req.history = queryBool("history")
            req.recall = queryValue("recall", "q", "query")
            req.resume = queryBool("resume")
            req.memory = queryBool("memory")
            req.newThread = queryBool("new_thread", "newThread", "new")
            req.focusComposer = queryBool("focus_composer", "focusComposer")
            req.toggle = queryBool("toggle")
            req.dropCap = queryBool("drop_cap", "dropCap")

        case "toggle":
            req.toggle = true

        case "history":
            req.history = true
            req.recall = queryValue("recall", "q", "query")

        case "recall":
            req.history = true
            if let first = pathParts.first, !first.isEmpty {
                req.recall = first
            } else {
                req.recall = queryValue("q", "query", "recall")
            }

        case "project", "projects":
            if let slug = pathParts.first, !slug.isEmpty {
                req.project = slug
            } else if let slug = queryValue("slug", "project") {
                req.project = slug
            } else {
                req.projects = true
            }

        case "schedule", "schedules":
            if let target = pathParts.first, !target.isEmpty {
                req.schedule = target
            } else if let target = queryValue("name", "target", "schedule") {
                req.schedule = target
            } else {
                req.schedules = true
            }

        case "memory":
            req.memory = true

        case "new":
            req.newThread = true
            req.focusComposer = true
            req.project = queryValue("project", "slug")

        case "resume":
            req.resume = true

        case "turn", "turns", "thread", "threads":
            if let first = pathParts.first, let id = ControlProtocol.parseNumericTurnArg(first) {
                req.turnId = id
            } else if let raw = queryValue("id", "turn_id", "turnId"),
                      let id = ControlProtocol.parseNumericTurnArg(raw)
            {
                req.turnId = id
            } else {
                req.history = true
            }

        default:
            return nil
        }

        // Allow only safe UI modifier query flags on any deep-link route.
        // Never allow untrusted URLs to set `config`, `socket`, `stateDir`, or `file`.
        if queryBool("focus_composer", "focusComposer") {
            req.focusComposer = true
        }
        if queryBool("toggle") {
            req.toggle = true
        }
        if queryBool("drop_cap", "dropCap") {
            req.dropCap = true
        }

        return req
    }
}

/// A button of a notification. `src/notify/compose.rs` decides which there are and
/// what they say.
public struct NotificationButton: Codable, Equatable, Sendable {
    /// What it does. A string, so that an unknown one is left out, not refused.
    public var id: String
    public var label: String

    public init(id: String, label: String) {
        self.id = id
        self.label = label
    }
}

public struct PresentNotificationRequest: Codable, Equatable, Sendable {
    public var title: String
    public var body: String
    /// What to copy, if that is not the body.
    public var text: String
    public var actions: [NotificationButton]
    public var urgency: String
    public var kind: String
    public var conversationId: UInt64?
    public var turnId: UInt64?

    public init(
        title: String,
        body: String,
        text: String = "",
        actions: [NotificationButton] = [],
        urgency: String = "normal",
        kind: String = "notification",
        conversationId: UInt64? = nil,
        turnId: UInt64? = nil
    ) {
        self.title = title
        self.body = body
        self.text = text
        self.actions = actions
        self.urgency = urgency
        self.kind = kind
        self.conversationId = conversationId
        self.turnId = turnId
    }

    public enum CodingKeys: String, CodingKey {
        case title
        case body
        case text
        case actions
        case urgency
        case kind
        case conversationId = "conversation_id"
        case turnId = "turn_id"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.body = try c.decodeIfPresent(String.self, forKey: .body) ?? ""
        self.text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        self.actions = try c.decodeIfPresent([NotificationButton].self, forKey: .actions) ?? []
        self.urgency = try c.decodeIfPresent(String.self, forKey: .urgency) ?? "normal"
        self.kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "notification"
        self.conversationId = try c.decodeIfPresent(UInt64.self, forKey: .conversationId)
        self.turnId = try c.decodeIfPresent(UInt64.self, forKey: .turnId)
    }

    public var isQuestion: Bool { kind.lowercased() == "question" }

    /// The whole text, which the body may show only in part.
    public var fullText: String { text.isEmpty ? body : text }
}

public struct DismissNotificationRequest: Codable, Equatable, Sendable {
    public var conversationId: UInt64?
    public var turnId: UInt64?

    public init(conversationId: UInt64? = nil, turnId: UInt64? = nil) {
        self.conversationId = conversationId
        self.turnId = turnId
    }

    public enum CodingKeys: String, CodingKey {
        case conversationId = "conversation_id"
        case turnId = "turn_id"
    }
}

public enum ControlRequest: Codable, Equatable, Sendable {
    case open(OpenRequest)
    case presentNotification(PresentNotificationRequest)
    case dismissNotification(DismissNotificationRequest)
    case ping

    private enum TypeKey: String, CodingKey {
        case type
    }

    public init(from decoder: Decoder) throws {
        let typeContainer = try decoder.container(keyedBy: TypeKey.self)
        let typeName = try typeContainer.decode(String.self, forKey: .type)
        switch typeName {
        case "open":
            self = .open(try OpenRequest(from: decoder))
        case "present_notification":
            self = .presentNotification(try PresentNotificationRequest(from: decoder))
        case "dismiss_notification":
            self = .dismissNotification(try DismissNotificationRequest(from: decoder))
        case "ping":
            self = .ping
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .type,
                in: typeContainer,
                debugDescription: "Unknown control request type: \(typeName)"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var typeContainer = encoder.container(keyedBy: TypeKey.self)
        switch self {
        case .open(let req):
            try typeContainer.encode("open", forKey: .type)
            try req.encode(to: encoder)
        case .presentNotification(let req):
            try typeContainer.encode("present_notification", forKey: .type)
            try req.encode(to: encoder)
        case .dismissNotification(let req):
            try typeContainer.encode("dismiss_notification", forKey: .type)
            try req.encode(to: encoder)
        case .ping:
            try typeContainer.encode("ping", forKey: .type)
        }
    }
}

public struct ControlReply: Codable, Equatable, Sendable {
    public let ok: Bool
    public let error: String?

    public init(ok: Bool, error: String? = nil) {
        self.ok = ok
        self.error = error
    }

    public static let success = ControlReply(ok: true, error: nil)

    public static func failure(_ message: String) -> ControlReply {
        ControlReply(ok: false, error: message)
    }
}

public enum CLIParseError: Error, LocalizedError, Equatable, Sendable {
    case helpRequested
    case versionRequested
    case missingValue(flag: String)
    case invalidTurnId(String)
    case unknownOption(String)
    case unexpectedPositional(String)

    public var errorDescription: String? {
        switch self {
        case .helpRequested:
            return ViewerCLIArgs.helpText
        case .versionRequested:
            return ViewerCLIArgs.versionText
        case .missingValue(let flag):
            return "Option \(flag) requires a value."
        case .invalidTurnId(let raw):
            return "Invalid turn ID: \(raw) (expected positive integer)."
        case .unknownOption(let flag):
            return "Unknown option: \(flag). Run with --help for usage."
        case .unexpectedPositional(let arg):
            return "Unexpected positional argument: \(arg)."
        }
    }
}

public enum ViewerCLIArgs {
    public static let versionText = "hey-computer-viewer 0.1.0 (macOS)"

    public static let helpText = """
    Usage: hey-computer-viewer [OPTIONS] [FILE | TURN_ID]

    Native macOS Liquid Glass app for Hey Computer.

    Options:
      --turn-id <ID>        Open the conversation for turn ID
      --schedule <NAME>     Open Schedule Inspector for a schedule ID or name
      --schedules           Open the Schedules overview
      --project <SLUG>      Open the Project Detail view for a project slug
      --projects            Open the Projects overview
      --history             Open the Conversations sidebar
      --recall <QUERY>      Open Conversations pre-filtered with a search query
      --resume              Reopen the last viewed conversation or schedule at saved scroll
      --memory              Open the Memory editor
      --new                 Start a new conversation
      --focus-composer      Focus the bottom prompt composer on open
      --toggle              Toggle window visibility (scratchpad mode)
      --drop-cap            Enable editorial drop caps
      --ask                 Show the floating prompt, for a new conversation
        --attach <PATH>       with a file, more than once for several
        --reply-to <ID>       to go on with the conversation of a turn
        --steer               and interrupt what it is doing
        --placeholder <TEXT>  with this text while nothing is typed
        --default <PROMPT>    that sends this if nothing is typed
        --hint <TEXT>         and says so
      --background          Ensure Hey Computer is running in the background without showing a window
      --config <PATH>       Path to config.toml
      --socket <PATH>       Daemon Unix socket path
      --state-dir <DIR>     State directory containing history.db
      -h, --help            Print this help message
      -V, --version         Print version information
    """

    public static func parse(
        _ args: [String],
        cwd: String = FileManager.default.currentDirectoryPath,
        fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }
    ) -> Result<OpenRequest, CLIParseError> {
        var req = OpenRequest()
        var ask = AskContext()
        var positional: String?
        var parsingOptions = true
        var i = 0

        func splitFlag(_ raw: String) -> (String, String?) {
            if let eq = raw.firstIndex(of: "=") {
                return (String(raw[..<eq]), String(raw[raw.index(after: eq)...]))
            }
            return (raw, nil)
        }

        func consumeValue(flag: String, inlineValue: String?) -> Result<String, CLIParseError> {
            if let v = inlineValue {
                return .success(v)
            }
            guard i + 1 < args.count else {
                return .failure(.missingValue(flag: flag))
            }
            i += 1
            return .success(args[i])
        }

        while i < args.count {
            let arg = args[i]

            if parsingOptions && arg == "--" {
                parsingOptions = false
                i += 1
                continue
            }

            if parsingOptions && arg.hasPrefix("-") && arg != "-" {
                let (flag, inlineValue) = splitFlag(arg)
                switch flag {
                case "-h", "--help":
                    return .failure(.helpRequested)
                case "-V", "--version":
                    return .failure(.versionRequested)
                case "--turn-id":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err):
                        return .failure(err)
                    case .success(let val):
                        guard let id = ControlProtocol.parseNumericTurnArg(val) else {
                            return .failure(.invalidTurnId(val))
                        }
                        req.turnId = id
                    }
                case "--schedule":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val): req.schedule = val
                    }
                case "--schedules":
                    req.schedules = true
                case "--project":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val): req.project = val
                    }
                case "--projects":
                    req.projects = true
                case "--history":
                    req.history = true
                case "--recall":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val):
                        req.recall = val
                        req.history = true
                    }
                case "--resume":
                    req.resume = true
                case "--memory":
                    req.memory = true
                case "--new":
                    req.newThread = true
                case "--focus-composer":
                    req.focusComposer = true
                case "--toggle":
                    req.toggle = true
                case "--drop-cap":
                    req.dropCap = true
                case "--background":
                    req.background = true
                case "--ask":
                    req.ask = true
                case "--steer":
                    ask.steer = true
                case "--attach", "--reply-to", "--placeholder", "--default", "--hint":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val):
                        switch flag {
                        case "--attach": ask.attachments.append(resolvePath(val, cwd: cwd))
                        case "--placeholder": ask.placeholder = val
                        case "--default": ask.defaultPrompt = val
                        case "--hint": ask.hint = val
                        default:
                            guard let id = ControlProtocol.parseNumericTurnArg(val) else {
                                return .failure(.invalidTurnId(val))
                            }
                            ask.replyTo = id
                        }
                    }
                case "--config":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val): req.config = resolvePath(val, cwd: cwd)
                    }
                case "--socket":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val): req.socket = resolvePath(val, cwd: cwd)
                    }
                case "--state-dir":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success(let val): req.stateDir = resolvePath(val, cwd: cwd)
                    }
                // Linux hey-computer-viewer compatibility flags accepted gracefully
                case "--width", "--height", "--name", "--force-theme", "--initial-find", "--snapshot":
                    switch consumeValue(flag: flag, inlineValue: inlineValue) {
                    case .failure(let err): return .failure(err)
                    case .success: break
                    }
                default:
                    // Ignore macOS LaunchServices process serial number flag `-psn_...`
                    if flag.hasPrefix("-psn_") {
                        break
                    }
                    return .failure(.unknownOption(flag))
                }
            } else {
                if positional != nil {
                    return .failure(.unexpectedPositional(arg))
                }
                positional = arg
            }

            i += 1
        }

        if ask != AskContext() {
            req.ask = true
            req.askContext = ask
        }

        if let rawPositional = positional {
            let resolved = resolvePath(rawPositional, cwd: cwd)
            if fileExists(resolved) || fileExists(rawPositional) {
                let targetPath = fileExists(resolved) ? resolved : rawPositional
                req.file = targetPath
                if req.turnId == nil, let answerId = ControlProtocol.parseAnswerFilenameTurnId(targetPath) {
                    req.turnId = answerId
                }
            } else if let numericId = ControlProtocol.parseNumericTurnArg(rawPositional) {
                if req.turnId == nil {
                    req.turnId = numericId
                }
            } else {
                req.file = resolved
            }
        }

        return .success(req)
    }

    private static func resolvePath(_ raw: String, cwd: String) -> String {
        if raw.hasPrefix("~") {
            return (raw as NSString).expandingTildeInPath
        }
        if raw.hasPrefix("/") {
            return URL(fileURLWithPath: raw).standardizedFileURL.path
        }
        return URL(fileURLWithPath: cwd, isDirectory: true)
            .appendingPathComponent(raw)
            .standardizedFileURL
            .path
    }
}
