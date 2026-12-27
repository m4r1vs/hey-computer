import AppKit
@preconcurrency import WebKit

/// One web view with one part, or a stretch of one.
///
/// The page is as high as what it shows and never scrolls by itself. Its script,
/// `assets/markdown.js`, runs in a content world of its own: the page's policy
/// allows no script, and what an answer might still smuggle in could not see the
/// script or its message handler.
@MainActor
final class MarkdownPage: WKWebView {
    static let world = WKContentWorld.world(name: "HeyComputerMarkdown")

    struct Content {
        var generation: Int
        var part: MarkdownPart
        var state: PartState
        /// Where the part begins, from the page's top edge.
        var offset: CGFloat
        /// Whether other pages show other stretches of the part.
        var isStretch = false
        /// How far its scrollers are moved sideways.
        var pans: [Int: CGFloat] = [:]
        /// Why a button of a code block did nothing, by the block's number.
        var notes: [Int: String] = [:]
    }

    var onMessage: ((PageMessage) -> Void)?
    var onLink: ((URL) -> Void)?
    /// Its process is gone, and with it all that it showed.
    var onDeath: (() -> Void)?

    /// How much it has shown, for the pool.
    private(set) var pointsShown: CGFloat = 0

    private var isReady = false
    private var hasLoaded = false
    private var content: Content?
    private var look: PageLook
    private var wheel = WheelLatch<NSEvent>()

    init(handler: PageSchemeHandler, store: WKWebsiteDataStore, script: String, look: PageLook) {
        self.look = look
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = store
        configuration.defaultWebpagePreferences.allowsContentJavaScript = false
        configuration.preferences.javaScriptCanOpenWindowsAutomatically = false
        configuration.preferences.isElementFullscreenEnabled = false
        configuration.setURLSchemeHandler(handler, forURLScheme: "hc")
        super.init(frame: NSRect(x: 0, y: 0, width: 760, height: 400), configuration: configuration)

        configuration.userContentController.add(WeakHandler(self), contentWorld: Self.world, name: "markdown")
        configuration.userContentController.addUserScript(WKUserScript(
            source: script, injectionTime: .atDocumentEnd, forMainFrameOnly: true, in: Self.world
        ))
        // The glass of the window shows through.
        setValue(false, forKey: "drawsBackground")
        underPageBackgroundColor = .clear
        allowsBackForwardNavigationGestures = false
        allowsMagnification = false
        allowsLinkPreview = false
        navigationDelegate = self
        uiDelegate = self
        load(URLRequest(url: PageShell.url))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    // MARK: Content

    /// With a new generation the page says when it has painted. With the same
    /// one it changes in place, as while an answer is written.
    func show(_ content: Content) {
        if content.generation != self.content?.generation {
            pointsShown += frame.height
        }
        self.content = content
        if isReady { send(content) }
    }

    func setStretch(_ isStretch: Bool) {
        guard content != nil, content?.isStretch != isStretch else { return }
        content?.isStretch = isStretch
        call("hcMarkdown.stretch(isStretch)", ["isStretch": isStretch])
    }

    func confirmCopy(_ number: Int) {
        call("hcMarkdown.copied(number)", ["number": number])
    }

    func pan(_ index: Int, to left: CGFloat) {
        call("hcMarkdown.pan(index, left)", ["index": index, "left": left])
    }

    func apply(_ look: PageLook) {
        self.look = look
        if isReady { send(look) }
    }

    /// Where a footnote is defined, from the start of the part.
    func rect(ofFootnote label: String) async -> CGRect? {
        await rect("return hcMarkdown.footnote(label)", ["label": label])
    }

    /// Selects the next words like these, or the first ones if `anew`, and says where
    /// they are. `nil` if there are no more.
    func select(_ words: String, backwards: Bool, caseSensitive: Bool, anew: Bool) async -> CGRect? {
        guard isReady else { return nil }
        if anew { await deselect() }
        let how = WKFindConfiguration()
        how.backwards = backwards
        how.caseSensitive = caseSensitive
        how.wraps = anew
        guard (try? await find(words, configuration: how))?.matchFound == true else { return nil }
        return await rect("return hcMarkdown.selected()", [:])
    }

    func hasFocusedControl() async -> Bool {
        let script = "document.activeElement !== null && document.activeElement !== document.body"
        return (try? await evaluateJavaScript(script, in: nil, contentWorld: Self.world)) as? Bool ?? false
    }

    func deselect() async {
        _ = try? await evaluateJavaScript("getSelection().removeAllRanges()", in: nil, contentWorld: Self.world)
    }

    private func rect(_ script: String, _ arguments: [String: Any]) async -> CGRect? {
        guard isReady else { return nil }
        let box = try? await callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: Self.world) as? [Double]
        guard let box, box.count == 4 else { return nil }
        return CGRect(x: box[0], y: box[1], width: box[2], height: box[3])
    }

    private func send(_ content: Content) {
        call("hcMarkdown.show(next)", ["next": [
            "generation": content.generation,
            "part": content.part.forPage,
            "state": content.state.forPage,
            "offset": content.offset,
            "isStretch": content.isStretch,
            "pans": keyed(content.pans) { $0 },
            "notes": keyed(content.notes) { $0 },
        ] as [String: Any]])
    }

    private func send(_ look: PageLook) {
        call("hcMarkdown.look(next)", ["next": [
            "isDark": look.isDark,
            "primaryRgb": look.primaryRgb,
            "secondaryRgb": look.secondaryRgb,
            "onPrimaryHex": look.onPrimaryHex,
            "dropCap": look.dropCap,
            "remarkable": look.remarkable,
            "remarkableDir": look.remarkableDir,
            "noOutput": look.noOutput,
        ] as [String: Any]])
    }

    private func call(_ function: String, _ arguments: [String: Any]) {
        guard isReady else { return }
        callAsyncJavaScript(function, arguments: arguments, in: nil, in: Self.world, completionHandler: nil)
    }

    fileprivate func receive(_ body: Any) {
        guard let message = PageMessage(body) else { return }
        if message == .ready {
            guard !isReady else { return }
            isReady = true
            send(look)
            if let content { send(content) }
        }
        onMessage?(message)
    }

    // MARK: Events

    override func scrollWheel(with event: NSEvent) {
        let now = wheel.route(
            event,
            phase: event.phase,
            momentum: event.momentumPhase,
            dx: event.scrollingDeltaX,
            dy: event.scrollingDeltaY
        )
        for (event, receiver) in now {
            switch receiver {
            case .page: super.scrollWheel(with: event)
            case .conversation: nextResponder?.scrollWheel(with: event)
            }
        }
    }

    override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
        super.willOpenMenu(menu, with: event)
        // The page is not a document: there is nothing to go back to or load again.
        let senseless = ["Reload", "GoBack", "GoForward", "OpenLinkInNewWindow", "OpenImageInNewWindow", "DownloadLinkedFile"]
        for item in menu.items where senseless.contains(where: { item.identifier?.rawValue == "WKMenuItemIdentifier\($0)" }) {
            menu.removeItem(item)
        }
    }
}

// MARK: - Navigation

extension MarkdownPage: WKNavigationDelegate, WKUIDelegate {
    /// It goes nowhere after its shell: no refresh, no form, no dropped file.
    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        if !hasLoaded, action.request.url == PageShell.url, action.targetFrame?.isMainFrame == true {
            hasLoaded = true
            decisionHandler(.allow)
            return
        }
        decisionHandler(.cancel)
        if action.navigationType == .linkActivated { open(action.request.url) }
    }

    func webView(
        _ webView: WKWebView,
        createWebViewWith configuration: WKWebViewConfiguration,
        for action: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        nil
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        isReady = false
        onDeath?()
    }

    private func open(_ url: URL?) {
        guard let url, ["http", "https", "mailto"].contains(url.scheme?.lowercased()) else { return }
        onLink?(url)
    }
}

/// The controller keeps its handlers alive, and the page keeps the controller.
private final class WeakHandler: NSObject, WKScriptMessageHandler {
    private weak var page: MarkdownPage?

    init(_ page: MarkdownPage) {
        self.page = page
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        page?.receive(message.body)
    }
}

// MARK: - What the script reads

private func keyed<Value>(_ values: [Int: Value], _ value: (Value) -> Any) -> [String: Any] {
    Dictionary(uniqueKeysWithValues: values.map { (String($0.key), value($0.value)) })
}

extension MarkdownPart {
    fileprivate var forPage: [String: Any] {
        [
            "html": html,
            "isFirst": isFirst,
            "hasDropCap": hasDropCap,
            "after": after?.rawValue ?? NSNull(),
            "headings": headings.map { ["level": $0.level, "text": $0.text] as [String: Any] },
            "detailsBefore": detailsBefore,
        ]
    }
}

extension PartState {
    fileprivate var forPage: [String: Any] {
        [
            "details": keyed(details) { $0 },
            "runs": keyed(runs, \.forPage),
            "remarkable": remarkable.mapValues(\.forPage),
        ]
    }
}

extension CodeRun {
    fileprivate var forPage: [String: Any] {
        guard case .finished(let result) = self else { return ["status": "running"] }
        var page: [String: Any] = ["stdout": result.stdout, "stderr": result.stderr]
        switch result.end {
        case .exit(let code):
            page["status"] = "exit"
            page["exitCode"] = code
        case .denied: page["status"] = "denied"
        case .timedOut: page["status"] = "timedOut"
        case .cancelled: page["status"] = "cancelled"
        }
        if let durationMs = result.durationMs { page["durationMs"] = durationMs }
        return page
    }
}

extension SendState {
    fileprivate var forPage: [String: Any] {
        switch self {
        case .sending: ["status": "sending"]
        case .sent(let message): ["status": "sent", "message": message]
        case .failed(let message): ["status": "error", "message": message]
        }
    }
}
