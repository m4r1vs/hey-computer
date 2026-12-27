import AppKit
import Foundation
@preconcurrency import WebKit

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
