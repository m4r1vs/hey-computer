import AppKit
import Foundation
import Observation
import Security
import SwiftUI
import ViewerShared
@preconcurrency import WebKit

// MARK: - Flexoki & Accent Palette Helpers

enum FlexokiPalette {
    static func color(hex: String, fallback: Color = .accentColor) -> Color {
        let cleaned = hex.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        guard cleaned.count == 6, let value = UInt64(cleaned, radix: 16) else {
            return fallback
        }
        let r = Double((value >> 16) & 0xFF) / 255.0
        let g = Double((value >> 8) & 0xFF) / 255.0
        let b = Double(value & 0xFF) / 255.0
        return Color(red: r, green: g, blue: b)
    }

    @MainActor
    static func primaryAccent(for themeManager: ThemeManager) -> Color {
        color(hex: themeManager.effectivePalette.primaryHex, fallback: .accentColor)
    }

    @MainActor
    static func secondaryAccent(for themeManager: ThemeManager) -> Color {
        color(hex: themeManager.effectivePalette.secondaryHex, fallback: .teal)
    }

    /// The background of Ghostty, which reads its colors as Display P3 on macOS.
    static func paperBackground(isDark: Bool) -> Color {
        isDark ? Color(.displayP3, red: 15 / 255, green: 10 / 255, blue: 9 / 255)
               : Color(.displayP3, red: 255 / 255, green: 252 / 255, blue: 240 / 255)
    }

    static func cardSurface(isDark: Bool) -> Color {
        isDark ? Color(red: 28 / 255, green: 27 / 255, blue: 26 / 255)
               : Color(red: 242 / 255, green: 240 / 255, blue: 229 / 255)
    }

    static func subtleBorder(isDark: Bool) -> Color {
        isDark ? Color.white.opacity(0.14) : Color.black.opacity(0.10)
    }

    static let red = Color(red: 175 / 255, green: 48 / 255, blue: 41 / 255)
    static let redDark = Color(red: 209 / 255, green: 77 / 255, blue: 65 / 255)
    static let orange = Color(red: 188 / 255, green: 82 / 255, blue: 21 / 255)
    static let orangeDark = Color(red: 218 / 255, green: 112 / 255, blue: 44 / 255)
    static let yellow = Color(red: 173 / 255, green: 131 / 255, blue: 1 / 255)
    static let yellowDark = Color(red: 208 / 255, green: 162 / 255, blue: 21 / 255)
    static let green = Color(red: 102 / 255, green: 128 / 255, blue: 11 / 255)
    static let greenDark = Color(red: 135 / 255, green: 154 / 255, blue: 57 / 255)
    static let cyan = Color(red: 36 / 255, green: 131 / 255, blue: 123 / 255)
    static let cyanDark = Color(red: 58 / 255, green: 169 / 255, blue: 159 / 255)
    static let blue = Color(red: 32 / 255, green: 94 / 255, blue: 166 / 255)
    static let blueDark = Color(red: 67 / 255, green: 133 / 255, blue: 190 / 255)
    static let purple = Color(red: 94 / 255, green: 64 / 255, blue: 157 / 255)
    static let purpleDark = Color(red: 139 / 255, green: 126 / 255, blue: 200 / 255)

    static func semanticGreen(isDark: Bool) -> Color { isDark ? greenDark : green }
    static func semanticOrange(isDark: Bool) -> Color { isDark ? orangeDark : orange }
    static func semanticRed(isDark: Bool) -> Color { isDark ? redDark : red }
    static func semanticCyan(isDark: Bool) -> Color { isDark ? cyanDark : cyan }
    static func semanticBlue(isDark: Bool) -> Color { isDark ? blueDark : blue }
    static func semanticPurple(isDark: Bool) -> Color { isDark ? purpleDark : purple }
    static func semanticYellow(isDark: Bool) -> Color { isDark ? yellowDark : yellow }
}

// MARK: - Declarative Content for Embedded Canvases

public enum CanvasDocument: Equatable, Sendable {
    case empty(title: String, subtitle: String)
    case projectHub(title: String, relPath: String, html: String)
    case markdown(title: String, filePath: String, html: String)
    case thread(ViewerThread)
}

public enum CanvasRole: Equatable, Sendable {
    case primary
    case embedded(id: String)
}

// MARK: - Canvas Bridge Target & Router

@MainActor
protocol CanvasEventTarget: AnyObject {
    var canvasRole: CanvasRole { get }
    func dispatchEvent(_ type: String, payload: [String: Any])
    func find(query: String, backwards: Bool, caseSensitive: Bool) async -> Bool
    func clearFind()
}

/// Coordinates host -> JS event dispatch and native `WKFindConfiguration` across
/// the primary thread/markdown canvas and any embedded project/schedule canvases,
/// without clobbering `AppState.onCanvasEvent`.
@MainActor
@Observable
public final class CanvasBridgeRouter {
    weak var primaryTarget: (any CanvasEventTarget)?
    private var embeddedTargets: [String: WeakCanvasTarget] = [:]
    public var activeEmbeddedId: String?
    public var lastFindMatched: Bool?

    private final class WeakCanvasTarget {
        weak var value: (any CanvasEventTarget)?
        init(_ value: any CanvasEventTarget) {
            self.value = value
        }
    }

    public init() {}

    func register(_ target: any CanvasEventTarget) {
        switch target.canvasRole {
        case .primary:
            primaryTarget = target
        case .embedded(let id):
            embeddedTargets[id] = WeakCanvasTarget(target)
            activeEmbeddedId = id
        }
    }

    func unregister(_ target: any CanvasEventTarget) {
        switch target.canvasRole {
        case .primary:
            if primaryTarget === target {
                primaryTarget = nil
            }
        case .embedded(let id):
            if embeddedTargets[id]?.value === target || embeddedTargets[id]?.value == nil {
                embeddedTargets.removeValue(forKey: id)
            }
            if activeEmbeddedId == id {
                activeEmbeddedId = nil
            }
        }
    }

    /// Route an event emitted by `AppState.onCanvasEvent` to the appropriate canvas(es).
    public func routeAppStateEvent(type: String, payload: [String: Any], selectedTab: SidebarTab) {
        pruneDeadTargets()

        let broadcastTypes: Set<String> = [
            "theme_changed",
            "palette_changed",
            "set_boot_flags",
            "code_run_started",
            "code_run_finished",
            "remarkable_result",
            "widget_ack",
        ]

        if broadcastTypes.contains(type) {
            primaryTarget?.dispatchEvent(type, payload: payload)
            for box in embeddedTargets.values {
                box.value?.dispatchEvent(type, payload: payload)
            }
            return
        }

        if type == "project_hub_loaded" {
            if let embedded = activeEmbeddedTarget(preferredPrefix: "project") {
                embedded.dispatchEvent(type, payload: payload)
            }
            return
        }

        if type == "thread_loaded" && selectedTab == .schedules {
            if let embedded = activeEmbeddedTarget(preferredPrefix: "schedule") {
                embedded.dispatchEvent(type, payload: payload)
            }
            return
        }

        primaryTarget?.dispatchEvent(type, payload: payload)
    }

    public func setPrimaryInsets(top: CGFloat, bottom: CGFloat) {
        let payload: [String: Any] = [
            "type": "set_insets",
            "top": Int(max(0, top.rounded())),
            "bottom": Int(max(0, bottom.rounded())),
        ]
        primaryTarget?.dispatchEvent("set_insets", payload: payload)
    }

    @discardableResult
    public func find(
        query: String,
        backwards: Bool = false,
        caseSensitive: Bool = false,
        selectedTab: SidebarTab
    ) async -> Bool {
        guard let target = activeFindTarget(for: selectedTab) else {
            lastFindMatched = nil
            return false
        }
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            target.clearFind()
            lastFindMatched = nil
            return false
        }
        let matched = await target.find(query: query, backwards: backwards, caseSensitive: caseSensitive)
        lastFindMatched = matched
        return matched
    }

    public func clearFind(selectedTab: SidebarTab) {
        lastFindMatched = nil
        primaryTarget?.clearFind()
        for box in embeddedTargets.values {
            box.value?.clearFind()
        }
        _ = selectedTab
    }

    private func activeFindTarget(for selectedTab: SidebarTab) -> (any CanvasEventTarget)? {
        pruneDeadTargets()
        switch selectedTab {
        case .projects:
            return activeEmbeddedTarget(preferredPrefix: "project") ?? primaryTarget
        case .schedules:
            return activeEmbeddedTarget(preferredPrefix: "schedule") ?? primaryTarget
        default:
            return primaryTarget
        }
    }

    private func activeEmbeddedTarget(preferredPrefix: String) -> (any CanvasEventTarget)? {
        if let activeId = activeEmbeddedId,
           activeId.hasPrefix(preferredPrefix),
           let target = embeddedTargets[activeId]?.value
        {
            return target
        }
        for (id, box) in embeddedTargets where id.hasPrefix(preferredPrefix) {
            if let target = box.value {
                return target
            }
        }
        return nil
    }

    private func pruneDeadTargets() {
        embeddedTargets = embeddedTargets.filter { $0.value.value != nil }
    }
}

// MARK: - Asset & Shell HTML Helpers

enum CanvasAssetResolver {
    static func mimeType(forPath path: String) -> String {
        switch URL(fileURLWithPath: path).pathExtension.lowercased() {
        case "css": return "text/css; charset=utf-8"
        case "js", "mjs": return "application/javascript; charset=utf-8"
        case "html", "htm": return "text/html; charset=utf-8"
        case "json": return "application/json; charset=utf-8"
        case "otf": return "font/otf"
        case "ttf": return "font/ttf"
        case "woff": return "font/woff"
        case "woff2": return "font/woff2"
        case "svg": return "image/svg+xml"
        case "png": return "image/png"
        case "jpg", "jpeg": return "image/jpeg"
        case "gif": return "image/gif"
        case "webp": return "image/webp"
        case "avif": return "image/avif"
        case "ico": return "image/x-icon"
        default: return "application/octet-stream"
        }
    }

    static func candidateAssetRoots(bootAssetsDir: String?) -> [URL] {
        var roots: [URL] = []

        if let resURL = Bundle.main.resourceURL {
            roots.append(resURL.appendingPathComponent("assets", isDirectory: true))
            roots.append(resURL)
        }

        if let dir = bootAssetsDir?.trimmingCharacters(in: .whitespacesAndNewlines), !dir.isEmpty {
            roots.append(URL(fileURLWithPath: dir, isDirectory: true))
        }

        // Development fallback: walk up from current working directory and executable URL
        // to locate repository `assets/` when launched via `swift run`.
        var probeDirs: [URL] = [
            URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true),
        ]
        if let exeDir = Bundle.main.executableURL?.deletingLastPathComponent() {
            probeDirs.append(exeDir)
        }

        for start in probeDirs {
            var current = start.standardizedFileURL
            for _ in 0..<8 {
                let candidate = current.appendingPathComponent("assets", isDirectory: true)
                if FileManager.default.fileExists(atPath: candidate.appendingPathComponent("canvas.js").path) {
                    roots.append(candidate)
                    break
                }
                let parent = current.deletingLastPathComponent()
                if parent.path == current.path { break }
                current = parent
            }
        }

        var unique: [URL] = []
        var seen = Set<String>()
        for url in roots {
            let resolved = url.resolvingSymlinksInPath().standardizedFileURL
            if seen.insert(resolved.path).inserted {
                unique.append(resolved)
            }
        }
        return unique
    }

    /// Safely resolve `relativePath` inside one of the allowed asset roots, blocking
    /// traversal (`..`), leading slashes, backslashes, null bytes, and symlink escapes.
    static func resolveAsset(relativePath rawRel: String, bootAssetsDir: String?) -> URL? {
        let trimmed = rawRel.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.contains("\0"),
              !trimmed.hasPrefix("/"),
              !trimmed.hasPrefix("\\"),
              !trimmed.contains("\\")
        else {
            return nil
        }

        let parts = trimmed.split(separator: "/", omittingEmptySubsequences: false)
        guard !parts.isEmpty else { return nil }
        for part in parts {
            if part.isEmpty || part == "." || part == ".." {
                return nil
            }
        }

        let fm = FileManager.default
        for root in candidateAssetRoots(bootAssetsDir: bootAssetsDir) {
            let rootReal = root.resolvingSymlinksInPath().standardizedFileURL
            let candidate = rootReal.appendingPathComponent(trimmed, isDirectory: false)
                .resolvingSymlinksInPath()
                .standardizedFileURL
            let prefix = rootReal.path.hasSuffix("/") ? rootReal.path : rootReal.path + "/"
            guard candidate.path.hasPrefix(prefix) else { continue }

            var isDir: ObjCBool = false
            if fm.fileExists(atPath: candidate.path, isDirectory: &isDir), !isDir.boolValue {
                return candidate
            }
        }
        return nil
    }

    /// What the turns of every app share.
    static func turnLook(bootAssetsDir: String?) -> Data? {
        resolveAsset(relativePath: "turn.json", bootAssetsDir: bootAssetsDir).flatMap { try? Data(contentsOf: $0) }
    }

    /// Canonical shared copy from `assets/copy.json`.
    static func sharedCopyData(bootAssetsDir: String?) -> Data? {
        resolveAsset(relativePath: "copy.json", bootAssetsDir: bootAssetsDir).flatMap { try? Data(contentsOf: $0) }
    }

    /// Escape JSON for safe embedding inside `<script type="application/json">`.
    static func escapeJSONForHTMLScript(_ json: String) -> String {
        var out = json
        out = out.replacingOccurrences(of: "&", with: "\\u0026")
        out = out.replacingOccurrences(of: "<", with: "\\u003c")
        out = out.replacingOccurrences(of: ">", with: "\\u003e")
        out = out.replacingOccurrences(of: "\u{2028}", with: "\\u2028")
        out = out.replacingOccurrences(of: "\u{2029}", with: "\\u2029")
        return out
    }

    static func escapeHTMLAttribute(_ raw: String) -> String {
        raw.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "\"", with: "&quot;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
    }

    static func generateCSPNonce() -> String {
        var bytes = [UInt8](repeating: 0, count: 16)
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        if status != errSecSuccess {
            var rng = SystemRandomNumberGenerator()
            for i in bytes.indices {
                bytes[i] = UInt8.random(in: 0...255, using: &rng)
            }
        }
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    @MainActor
    static func buildShellHTML(
        appState: AppState,
        topInset: Int,
        bottomInset: Int
    ) -> String {
        let nonce = generateCSPNonce()
        let themeManager = appState.themeManager
        let pref = themeManager.preference.rawValue
        let sysDark = themeManager.systemDark
        let resolved = themeManager.resolvedTheme
        let isDark = themeManager.isDark
        let palette = themeManager.effectivePalette
        let flags = appState.bootFlags

        let bootDict: [String: Any] = [
            "theme": pref,
            "systemDark": sysDark,
            "dropCap": flags.dropCap,
            "showTurnInfo": flags.showTurnInfo,
            "todayJournalPath": flags.todayJournalPath,
            "remarkableAvailable": flags.remarkableAvailable,
            "remarkableDir": flags.remarkableDir,
            "activatedDayPlanDates": flags.activatedDayPlanDates,
            "profileThinkingLabels": appState.profileThinkingLabels,
            "palette": [
                "primaryHex": palette.primaryHex,
                "secondaryHex": palette.secondaryHex,
                "primaryRgb": palette.primaryRgb,
                "secondaryRgb": palette.secondaryRgb,
                "onPrimaryHex": palette.onPrimaryHex,
            ],
            "insets": [
                "top": topInset,
                "bottom": bottomInset,
            ],
        ]

        let bootJSON: String
        if JSONSerialization.isValidJSONObject(bootDict),
           let data = try? JSONSerialization.data(withJSONObject: bootDict, options: []),
           let raw = String(data: data, encoding: .utf8)
        {
            bootJSON = escapeJSONForHTMLScript(raw)
        } else {
            bootJSON = "{}"
        }

        // The page may fetch nothing, so it carries what `turn.js` and `canvas.js` draw from.
        let turnLook = turnLook(bootAssetsDir: flags.assetsDir).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
        let copyJSON = sharedCopyData(bootAssetsDir: flags.assetsDir).map { String(decoding: $0, as: UTF8.self) } ?? "{}"

        let csp = [
            "default-src 'none'",
            "script-src 'self' hc://app 'nonce-\(nonce)'",
            "style-src 'self' hc://app 'unsafe-inline'",
            "img-src 'self' hc://app hc://local data: https: http:",
            "font-src 'self' hc://app data:",
            "frame-src about: data:",
            "connect-src 'none'",
            "object-src 'none'",
            "base-uri 'none'",
            "form-action 'none'",
        ].joined(separator: "; ") + ";"

        let htmlClass = isDark ? "theme-dark dark" : "theme-light light"
        var bodyClasses: [String] = []
        if flags.dropCap { bodyClasses.append("drop-cap-enabled") }
        bodyClasses.append(flags.showTurnInfo ? "show-turn-info" : "hide-turn-info")
        let bodyClassAttr = bodyClasses.joined(separator: " ")

        let inlineStyle = [
            "--primary-color: \(escapeHTMLAttribute(palette.primaryRgb))",
            "--secondary-color: \(escapeHTMLAttribute(palette.secondaryRgb))",
            "--on-primary-color: \(escapeHTMLAttribute(palette.onPrimaryHex))",
            "--on-accent-color: \(escapeHTMLAttribute(palette.onPrimaryHex))",
            "--hc-top-inset: \(max(0, topInset))px",
            "--hc-bottom-inset: \(max(0, bottomInset))px",
        ].joined(separator: "; ")

        return """
        <!doctype html>
        <html lang="en" data-theme="\(escapeHTMLAttribute(pref))" data-system-dark="\(sysDark ? "true" : "false")" data-resolved-theme="\(escapeHTMLAttribute(resolved))" data-glass\(appState.isPrompt ? " data-prompt" : "") class="\(htmlClass)" style="\(inlineStyle)">
        <head>
          <meta charset="utf-8">
          <meta name="viewport" content="width=device-width, initial-scale=1">
          <meta http-equiv="Content-Security-Policy" content="\(escapeHTMLAttribute(csp))">
          <link rel="stylesheet" href="hc://app/viewer.css">
          <link rel="stylesheet" href="hc://app/turn.css">
          <link rel="stylesheet" href="hc://app/macos-canvas.css">
        </head>
        <body class="\(bodyClassAttr)">
          <script type="application/json" id="hc-boot-data">\(bootJSON)</script>
          <script type="application/json" id="hc-turn-look">\(escapeJSONForHTMLScript(turnLook))</script>
          <script type="application/json" id="hc-copy">\(escapeJSONForHTMLScript(copyJSON))</script>
          <main class="reading-shell" id="hc-reading-shell">
            <div class="reading-column" id="hc-reading-column"></div>
          </main>
          <script src="hc://app/widgets.js" nonce="\(nonce)"></script>
          <script src="hc://app/turn.js" nonce="\(nonce)"></script>
          <script src="hc://app/canvas.js" nonce="\(nonce)"></script>
        </body>
        </html>
        """
    }
}

// MARK: - Custom WKURLSchemeHandler (`hc://app/...` & `hc://local/...`)

@MainActor
final class HCURLSchemeHandler: NSObject, WKURLSchemeHandler {
    private nonisolated static let maxLocalImageBytes = 50 * 1024 * 1024

    private weak var appState: AppState?
    private let initialTopInset: Int
    private let initialBottomInset: Int
    private var activeTasks: [ObjectIdentifier: Task<Void, Never>] = [:]
    private var stoppedTasks: Set<ObjectIdentifier> = []

    init(appState: AppState, initialTopInset: Int = 64, initialBottomInset: Int = 140) {
        self.appState = appState
        self.initialTopInset = initialTopInset
        self.initialBottomInset = initialBottomInset
    }

    func webView(_ webView: WKWebView, start urlSchemeTask: any WKURLSchemeTask) {
        let taskId = ObjectIdentifier(urlSchemeTask as AnyObject)
        stoppedTasks.remove(taskId)

        guard let url = urlSchemeTask.request.url else {
            respond(urlSchemeTask, taskId: taskId, url: URL(string: "hc://app/")!, status: 400, mime: "text/plain", data: Data())
            return
        }

        let host = (url.host ?? "").lowercased()

        switch host {
        case "app":
            handleAppAssetRequest(url: url, task: urlSchemeTask, taskId: taskId)

        case "local":
            handleLocalImageRequest(url: url, task: urlSchemeTask, taskId: taskId)

        default:
            respond(urlSchemeTask, taskId: taskId, url: url, status: 403, mime: "text/plain", data: Data())
        }
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: any WKURLSchemeTask) {
        let taskId = ObjectIdentifier(urlSchemeTask as AnyObject)
        stoppedTasks.insert(taskId)
        activeTasks.removeValue(forKey: taskId)?.cancel()
    }

    private func handleAppAssetRequest(url: URL, task: any WKURLSchemeTask, taskId: ObjectIdentifier) {
        let rawPath = url.path
        let trimmed = rawPath.hasPrefix("/") ? String(rawPath.dropFirst()) : rawPath

        if trimmed.isEmpty || trimmed == "index.html" {
            guard let appState else {
                respond(task, taskId: taskId, url: url, status: 503, mime: "text/plain", data: Data())
                return
            }
            let html = CanvasAssetResolver.buildShellHTML(
                appState: appState,
                topInset: initialTopInset,
                bottomInset: initialBottomInset
            )
            respond(
                task,
                taskId: taskId,
                url: url,
                status: 200,
                mime: "text/html; charset=utf-8",
                data: Data(html.utf8)
            )
            return
        }

        let assetsDir = appState?.bootFlags.assetsDir
        guard let assetURL = CanvasAssetResolver.resolveAsset(relativePath: trimmed, bootAssetsDir: assetsDir),
              let data = try? Data(contentsOf: assetURL)
        else {
            respond(task, taskId: taskId, url: url, status: 404, mime: "text/plain; charset=utf-8", data: Data())
            return
        }

        let mime = CanvasAssetResolver.mimeType(forPath: assetURL.path)
        respond(task, taskId: taskId, url: url, status: 200, mime: mime, data: data)
    }

    private func handleLocalImageRequest(url: URL, task: any WKURLSchemeTask, taskId: ObjectIdentifier) {
        guard let appState else {
            respond(task, taskId: taskId, url: url, status: 403, mime: "text/plain", data: Data())
            return
        }

        let uri = url.absoluteString
        let asyncTask = Task { @MainActor [weak self] in
            defer { self?.activeTasks.removeValue(forKey: taskId) }
            guard let self, !self.stoppedTasks.contains(taskId), !Task.isCancelled else { return }

            do {
                let resolved = try await appState.resolveLocalImage(uri: uri)
                guard !self.stoppedTasks.contains(taskId), !Task.isCancelled else { return }

                let imageData: Data?
                if let b64 = resolved.dataBase64, !b64.isEmpty {
                    imageData = Data(base64Encoded: b64)
                } else if let filePath = resolved.path, !filePath.isEmpty {
                    imageData = await Task.detached(priority: .userInitiated) {
                        Self.readBoundedFile(atPath: filePath, maxBytes: Self.maxLocalImageBytes)
                    }.value
                } else {
                    imageData = nil
                }

                guard !self.stoppedTasks.contains(taskId), !Task.isCancelled else { return }
                if let bytes = imageData {
                    self.respond(task, taskId: taskId, url: url, status: 200, mime: resolved.mime, data: bytes)
                } else {
                    self.respond(task, taskId: taskId, url: url, status: 404, mime: "text/plain", data: Data())
                }
            } catch {
                guard !self.stoppedTasks.contains(taskId), !Task.isCancelled else { return }
                self.respond(task, taskId: taskId, url: url, status: 403, mime: "text/plain", data: Data())
            }
        }
        activeTasks[taskId] = asyncTask
    }

    private nonisolated static func readBoundedFile(atPath path: String, maxBytes: Int) -> Data? {
        let fm = FileManager.default
        guard let attrs = try? fm.attributesOfItem(atPath: path),
              let fileType = attrs[.type] as? FileAttributeType,
              fileType == .typeRegular,
              let sizeNum = attrs[.size] as? NSNumber,
              sizeNum.intValue <= maxBytes
        else {
            return nil
        }
        return try? Data(contentsOf: URL(fileURLWithPath: path))
    }

    private func respond(
        _ task: any WKURLSchemeTask,
        taskId: ObjectIdentifier,
        url: URL,
        status: Int,
        mime: String,
        data: Data
    ) {
        guard !stoppedTasks.contains(taskId) else {
            stoppedTasks.remove(taskId)
            return
        }
        let headers: [String: String] = [
            "Content-Type": mime,
            "Content-Length": "\(data.count)",
            "Cache-Control": "no-store",
        ]
        if let http = HTTPURLResponse(
            url: url,
            statusCode: status,
            httpVersion: "HTTP/1.1",
            headerFields: headers
        ) {
            task.didReceive(http)
        } else {
            let fallback = URLResponse(
                url: url,
                mimeType: mime,
                expectedContentLength: data.count,
                textEncodingName: mime.contains("utf-8") ? "utf-8" : nil
            )
            task.didReceive(fallback)
        }
        if !data.isEmpty {
            task.didReceive(data)
        }
        task.didFinish()
    }
}

// MARK: - Weak WKScriptMessageHandler Proxy (Prevents Retain Cycles)

@MainActor
private final class WeakScriptMessageHandler: NSObject, WKScriptMessageHandler {
    private weak var delegate: (any WKScriptMessageHandler)?

    init(_ delegate: any WKScriptMessageHandler) {
        self.delegate = delegate
    }

    func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage
    ) {
        delegate?.userContentController(userContentController, didReceive: message)
    }
}

// MARK: - Transparent Container NSView

private final class TransparentCanvasContainerView: NSView {
    let webView: WKWebView

    init(webView: WKWebView) {
        self.webView = webView
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = NSColor.clear.cgColor

        webView.translatesAutoresizingMaskIntoConstraints = false
        addSubview(webView)
        NSLayoutConstraint.activate([
            webView.leadingAnchor.constraint(equalTo: leadingAnchor),
            webView.trailingAnchor.constraint(equalTo: trailingAnchor),
            webView.topAnchor.constraint(equalTo: topAnchor),
            webView.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }
}

// MARK: - CanvasWebView (NSViewRepresentable)

public struct CanvasWebView: NSViewRepresentable {
    public let appState: AppState
    public let router: CanvasBridgeRouter
    public let role: CanvasRole
    public var document: CanvasDocument?
    public var topInset: CGFloat
    public var bottomInset: CGFloat
    public var isHidden: Bool

    public init(
        appState: AppState,
        router: CanvasBridgeRouter,
        role: CanvasRole = .primary,
        document: CanvasDocument? = nil,
        topInset: CGFloat = 64,
        bottomInset: CGFloat = 140,
        isHidden: Bool = false
    ) {
        self.appState = appState
        self.router = router
        self.role = role
        self.document = document
        self.topInset = topInset
        self.bottomInset = bottomInset
        self.isHidden = isHidden
    }

    public func makeCoordinator() -> Coordinator {
        Coordinator(appState: appState, router: router, role: role)
    }

    public func makeNSView(context: Context) -> NSView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.allowsContentJavaScript = true
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.preferences.isElementFullscreenEnabled = false

        let userContent = WKUserContentController()
        let startScript = WKUserScript(
            source: appState.resolvedStartBridgeJs(),
            injectionTime: .atDocumentStart,
            forMainFrameOnly: true
        )
        userContent.addUserScript(startScript)
        userContent.add(WeakScriptMessageHandler(context.coordinator), name: "hc")
        config.userContentController = userContent

        let schemeHandler = HCURLSchemeHandler(
            appState: appState,
            initialTopInset: Int(max(0, topInset.rounded())),
            initialBottomInset: Int(max(0, bottomInset.rounded()))
        )
        config.setURLSchemeHandler(schemeHandler, forURLScheme: "hc")

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.setValue(false, forKey: "drawsBackground")
        webView.underPageBackgroundColor = .clear
        webView.allowsBackForwardNavigationGestures = false
        webView.allowsMagnification = false
        webView.navigationDelegate = context.coordinator
        webView.uiDelegate = context.coordinator
        webView.isHidden = isHidden

        let container = TransparentCanvasContainerView(webView: webView)
        context.coordinator.attach(webView: webView, schemeHandler: schemeHandler)
        context.coordinator.updateInsetsIfNeeded(top: topInset, bottom: bottomInset)
        if let document {
            context.coordinator.updateEmbeddedDocumentIfNeeded(document)
        }

        if let indexURL = URL(string: "hc://app/index.html") {
            webView.load(URLRequest(url: indexURL))
        }
        return container
    }

    public func updateNSView(_ nsView: NSView, context: Context) {
        guard let container = nsView as? TransparentCanvasContainerView else { return }
        if container.webView.isHidden != isHidden {
            container.webView.isHidden = isHidden
        }
        context.coordinator.updateInsetsIfNeeded(top: topInset, bottom: bottomInset)
        if let document {
            context.coordinator.updateEmbeddedDocumentIfNeeded(document)
        }
    }

    public static func dismantleNSView(_ nsView: NSView, coordinator: Coordinator) {
        coordinator.detach()
        if let container = nsView as? TransparentCanvasContainerView {
            container.webView.navigationDelegate = nil
            container.webView.uiDelegate = nil
            container.webView.configuration.userContentController.removeScriptMessageHandler(forName: "hc")
            container.webView.stopLoading()
        }
    }

    // MARK: - Coordinator

    @MainActor
    public final class Coordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate, WKUIDelegate, CanvasEventTarget {
        let canvasRole: CanvasRole
        private weak var appState: AppState?
        private weak var router: CanvasBridgeRouter?
        private weak var webView: WKWebView?
        private var schemeHandler: HCURLSchemeHandler?

        private var isEmbeddedReady = false
        private var pendingEmbeddedEvents: [(String, [String: Any])] = []
        private var lastRenderedDocument: CanvasDocument?
        private var lastTopInset: Int = -1
        private var lastBottomInset: Int = -1

        init(appState: AppState, router: CanvasBridgeRouter, role: CanvasRole) {
            self.appState = appState
            self.router = router
            self.canvasRole = role
        }

        func attach(webView: WKWebView, schemeHandler: HCURLSchemeHandler) {
            self.webView = webView
            self.schemeHandler = schemeHandler
            router?.register(self)
        }

        func detach() {
            router?.unregister(self)
            webView = nil
            schemeHandler = nil
            pendingEmbeddedEvents.removeAll()
        }

        func updateInsetsIfNeeded(top: CGFloat, bottom: CGFloat) {
            let t = Int(max(0, top.rounded()))
            let b = Int(max(0, bottom.rounded()))
            guard t != lastTopInset || b != lastBottomInset else { return }
            lastTopInset = t
            lastBottomInset = b
            dispatchEvent("set_insets", payload: [
                "type": "set_insets",
                "top": t,
                "bottom": b,
            ])
        }

        func updateEmbeddedDocumentIfNeeded(_ document: CanvasDocument) {
            guard case .embedded = canvasRole else { return }
            guard document != lastRenderedDocument else { return }
            lastRenderedDocument = document
            pushEmbeddedDocument(document)
        }

        private func pushEmbeddedDocument(_ document: CanvasDocument) {
            switch document {
            case .empty(let title, let subtitle):
                dispatchEvent("clear_canvas", payload: [
                    "type": "clear_canvas",
                    "title": title,
                    "subtitle": subtitle,
                ])

            case .projectHub(let title, let relPath, let html):
                dispatchEvent("project_hub_loaded", payload: [
                    "type": "project_hub_loaded",
                    "title": title,
                    "relPath": relPath,
                    "html": html,
                ])

            case .markdown(let title, let filePath, let html):
                dispatchEvent("markdown_loaded", payload: [
                    "type": "markdown_loaded",
                    "title": title,
                    "filePath": filePath,
                    "html": html,
                ])

            case .thread(let thread):
                if let encoded = try? AnyCodable.fromEncodable(thread),
                   let threadObj = encoded.toFoundationObject() as? [String: Any]
                {
                    let dates = appState?.bootFlags.activatedDayPlanDates ?? []
                    dispatchEvent("thread_loaded", payload: [
                        "type": "thread_loaded",
                        "thread": threadObj,
                        "activatedDayPlanDates": dates,
                    ])
                }
            }
        }

        // MARK: - CanvasEventTarget

        func dispatchEvent(_ type: String, payload: [String: Any]) {
            var enriched = payload
            enriched["type"] = type

            if case .embedded = canvasRole, !isEmbeddedReady {
                pendingEmbeddedEvents.append((type, enriched))
                return
            }

            evaluateDispatch(enriched)
        }

        private func evaluateDispatch(_ dict: [String: Any]) {
            guard let webView,
                  JSONSerialization.isValidJSONObject(dict),
                  let data = try? JSONSerialization.data(withJSONObject: dict, options: []),
                  var json = String(data: data, encoding: .utf8)
            else {
                return
            }
            json = json
                .replacingOccurrences(of: "\u{2028}", with: "\\u2028")
                .replacingOccurrences(of: "\u{2029}", with: "\\u2029")
            let js = "window.__hcDispatch && window.__hcDispatch(\(json));"
            webView.evaluateJavaScript(js, completionHandler: nil)
        }

        func find(query: String, backwards: Bool, caseSensitive: Bool) async -> Bool {
            guard let webView else { return false }
            let config = WKFindConfiguration()
            config.backwards = backwards
            config.caseSensitive = caseSensitive
            config.wraps = true
            return await withCheckedContinuation { continuation in
                webView.find(query, configuration: config) { result in
                    continuation.resume(returning: result.matchFound)
                }
            }
        }

        func clearFind() {
            guard let webView else { return }
            webView.find("", configuration: WKFindConfiguration()) { _ in }
            webView.evaluateJavaScript("window.getSelection && window.getSelection().removeAllRanges();", completionHandler: nil)
        }

        // MARK: - WKScriptMessageHandler

        public func userContentController(
            _ userContentController: WKUserContentController,
            didReceive message: WKScriptMessage
        ) {
            guard message.name == "hc",
                  let rawJSON = message.body as? String,
                  let appState
            else {
                return
            }

            if case .embedded = canvasRole {
                // Authenticate IPC token in constant time first before checking `canvas_ready`.
                guard let data = rawJSON.data(using: .utf8),
                      let envelope = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let token = envelope["token"] as? String,
                      AppState.constantTimeEqual(token, appState.ipcToken),
                      let payload = envelope["payload"] as? [String: Any]
                else {
                    return
                }

                let msgType = payload["type"] as? String ?? ""
                if msgType == "canvas_ready" {
                    handleEmbeddedCanvasReady(appState: appState)
                    return
                }
                if msgType == "scroll_changed" {
                    return
                }
                appState.handleCanvasMessage(payload)
                return
            }

            // Primary canvas forwards directly through AppState's constant-time verifier.
            appState.verifyAndHandleWebMessage(rawJSON)
        }

        private func handleEmbeddedCanvasReady(appState: AppState) {
            isEmbeddedReady = true

            if let themeDict = AnyCodable.object(appState.themeManager.themeChangedPayload()).toFoundationObject() as? [String: Any] {
                evaluateDispatch(themeDict)
            }
            if let paletteDict = AnyCodable.object(appState.themeManager.paletteChangedPayload()).toFoundationObject() as? [String: Any] {
                evaluateDispatch(paletteDict)
            }
            evaluateDispatch([
                "type": "set_boot_flags",
                "remarkableAvailable": appState.bootFlags.remarkableAvailable,
                "remarkableDir": appState.bootFlags.remarkableDir,
                "todayJournalPath": appState.bootFlags.todayJournalPath,
                "activatedDayPlanDates": appState.bootFlags.activatedDayPlanDates,
                "dropCap": appState.bootFlags.dropCap,
                "showTurnInfo": appState.bootFlags.showTurnInfo,
            ])

            if lastTopInset >= 0 && lastBottomInset >= 0 {
                evaluateDispatch([
                    "type": "set_insets",
                    "top": lastTopInset,
                    "bottom": lastBottomInset,
                ])
            }

            let queued = pendingEmbeddedEvents
            pendingEmbeddedEvents.removeAll()
            for (_, payload) in queued {
                evaluateDispatch(payload)
            }
        }

        // MARK: - WKNavigationDelegate

        public func webView(
            _ webView: WKWebView,
            decidePolicyFor navigationAction: WKNavigationAction,
            decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
        ) {
            guard let url = navigationAction.request.url else {
                decisionHandler(.cancel)
                return
            }

            let scheme = (url.scheme ?? "").lowercased()
            let host = (url.host ?? "").lowercased()
            let isMainFrame = navigationAction.targetFrame?.isMainFrame ?? false

            // Allow our app shell assets and empty/srcdoc documents (used by sandboxed widgets).
            if scheme == "hc" && host == "app" {
                decisionHandler(.allow)
                return
            }
            if url.absoluteString == "about:blank" || url.absoluteString == "about:srcdoc" {
                decisionHandler(.allow)
                return
            }
            if !isMainFrame && scheme == "data" {
                decisionHandler(.allow)
                return
            }

            // Open clicked external http/https/mailto links in the OS default browser.
            if ["http", "https", "mailto"].contains(scheme) {
                if navigationAction.navigationType == .linkActivated || navigationAction.targetFrame == nil {
                    NSWorkspace.shared.open(url)
                }
                decisionHandler(.cancel)
                return
            }

            decisionHandler(.cancel)
        }

        // MARK: - WKUIDelegate (`target="_blank"` link clicks)

        public func webView(
            _ webView: WKWebView,
            createWebViewWith configuration: WKWebViewConfiguration,
            for navigationAction: WKNavigationAction,
            windowFeatures: WKWindowFeatures
        ) -> WKWebView? {
            if let url = navigationAction.request.url,
               let scheme = url.scheme?.lowercased(),
               ["http", "https", "mailto"].contains(scheme)
            {
                NSWorkspace.shared.open(url)
            }
            return nil
        }
    }
}

// MARK: - Offscreen WKWebView PDF Exporter

@MainActor
final class OffscreenPDFExporter: NSObject, WKNavigationDelegate {
    private static let strictExportCSPMetaTag =
        #"<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src 'self' hc://local data:; font-src 'self' hc://app data:; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none';">"#

    private var webView: WKWebView?
    private var schemeHandler: HCURLSchemeHandler?
    private var loadContinuation: CheckedContinuation<Void, Error>?
    private var hasConsumedInitialNavigation = false

    enum ExportPDFError: LocalizedError {
        case timedOut
        case navigationFailed(String)

        var errorDescription: String? {
            switch self {
            case .timedOut: return "PDF rendering timed out."
            case .navigationFailed(let msg): return "PDF rendering failed: \(msg)"
            }
        }
    }

    static func injectStrictCSP(into html: String) -> String {
        if let headRange = html.range(
            of: #"<head(?:\s[^>]*)?>"#,
            options: [.regularExpression, .caseInsensitive]
        ) {
            var hardened = html
            hardened.insert(contentsOf: "\n  " + strictExportCSPMetaTag, at: headRange.upperBound)
            return hardened
        }
        return strictExportCSPMetaTag + "\n" + html
    }

    func renderHTMLToPDF(html: String, appState: AppState) async throws -> Data {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        config.preferences.javaScriptCanOpenWindowsAutomatically = false

        let handler = HCURLSchemeHandler(appState: appState, initialTopInset: 0, initialBottomInset: 0)
        config.setURLSchemeHandler(handler, forURLScheme: "hc")
        self.schemeHandler = handler

        let view = WKWebView(frame: NSRect(x: 0, y: 0, width: 794, height: 1123), configuration: config)
        view.navigationDelegate = self
        self.webView = view
        self.hasConsumedInitialNavigation = false

        defer {
            view.navigationDelegate = nil
            view.stopLoading()
            self.webView = nil
            self.schemeHandler = nil
            self.hasConsumedInitialNavigation = false
        }

        let hardenedHTML = Self.injectStrictCSP(into: html)

        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            self.loadContinuation = continuation
            view.loadHTMLString(hardenedHTML, baseURL: URL(string: "hc://app/"))

            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(15))
                if let pending = self?.loadContinuation {
                    self?.loadContinuation = nil
                    pending.resume(throwing: ExportPDFError.timedOut)
                }
            }
        }

        // Allow fonts and MathML layout to settle before snapshotting to PDF.
        try? await Task.sleep(for: .milliseconds(120))

        let pdfConfig = WKPDFConfiguration()
        return try await withCheckedThrowingContinuation { continuation in
            view.createPDF(configuration: pdfConfig) { result in
                continuation.resume(with: result)
            }
        }
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor navigationAction: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        let isMainFrame = navigationAction.targetFrame?.isMainFrame ?? false
        let urlString = navigationAction.request.url?.absoluteString ?? ""

        if !hasConsumedInitialNavigation,
           isMainFrame,
           navigationAction.navigationType == .other,
           urlString == "about:blank" || urlString == "hc://app/"
        {
            hasConsumedInitialNavigation = true
            decisionHandler(.allow)
            return
        }

        decisionHandler(.cancel)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        if let pending = loadContinuation {
            loadContinuation = nil
            pending.resume()
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) {
        if let pending = loadContinuation {
            loadContinuation = nil
            pending.resume(throwing: ExportPDFError.navigationFailed(error.localizedDescription))
        }
    }

    func webView(
        _ webView: WKWebView,
        didFailProvisionalNavigation navigation: WKNavigation!,
        withError error: any Error
    ) {
        if let pending = loadContinuation {
            loadContinuation = nil
            pending.resume(throwing: ExportPDFError.navigationFailed(error.localizedDescription))
        }
    }
}
