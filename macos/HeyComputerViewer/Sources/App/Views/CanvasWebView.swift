import AppKit
import Foundation
import SwiftUI
import ViewerShared
@preconcurrency import WebKit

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
