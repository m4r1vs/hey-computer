import Foundation
@preconcurrency import WebKit

/// Where a page gets what it is made of. Closures, so that nothing in this
/// module knows the app's state or its socket.
public struct MarkdownAssets {
    /// The content of a file of `assets/`.
    public var file: @MainActor (String) -> Data?
    /// The image behind an `hc://local/…` address, and its type. The app decides
    /// which files an answer may show.
    public var image: @MainActor (URL) async -> (data: Data, mime: String)?

    public init(
        file: @escaping @MainActor (String) -> Data?,
        image: @escaping @MainActor (URL) async -> (data: Data, mime: String)?
    ) {
        self.file = file
        self.image = image
    }
}

/// How every page looks.
public struct PageLook: Equatable, Sendable {
    public var isDark: Bool
    /// `r, g, b`, as the style sheets want it.
    public var primaryRgb: String
    public var secondaryRgb: String
    public var onPrimaryHex: String
    public var dropCap: Bool
    /// Whether links in reading lists have a button.
    public var remarkable: Bool
    public var remarkableDir: String
    /// What stands for the output of a run that printed nothing (`copy.json`).
    public var noOutput: String

    public init(
        isDark: Bool,
        primaryRgb: String,
        secondaryRgb: String,
        onPrimaryHex: String,
        dropCap: Bool = false,
        remarkable: Bool = false,
        remarkableDir: String = "",
        noOutput: String = ""
    ) {
        self.isDark = isDark
        self.primaryRgb = primaryRgb
        self.secondaryRgb = secondaryRgb
        self.onPrimaryHex = onPrimaryHex
        self.dropCap = dropCap
        self.remarkable = remarkable
        self.remarkableDir = remarkableDir
        self.noOutput = noOutput
    }
}

enum PageShell {
    static let url = URL(string: "hc://app/markdown.html")!

    /// All that a page may load from the app.
    static let files = [
        "viewer.css": "text/css; charset=utf-8",
        "macos-canvas.css": "text/css; charset=utf-8",
        "markdown.css": "text/css; charset=utf-8",
        "fonts/Euler-Math.otf": "font/otf",
    ]

    /// No script at all: ours does not come through the page (`MarkdownPage`).
    /// Style attributes are what the renderer aligns table cells with; a style
    /// element or a foreign style sheet is refused. Web images are allowed, as
    /// the renderer allows them.
    static let policy = [
        "default-src 'none'",
        "script-src 'none'",
        "style-src hc://app",
        "style-src-attr 'unsafe-inline'",
        "img-src hc://local https: http:",
        "font-src hc://app",
        "connect-src 'none'",
        "frame-src 'none'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
    ].joined(separator: "; ")

    static let html = """
        <!doctype html>
        <html lang="en" data-glass>
        <head>
          <meta charset="utf-8">
          <meta http-equiv="Content-Security-Policy" content="\(policy)">
          <link rel="stylesheet" href="hc://app/viewer.css">
          <link rel="stylesheet" href="hc://app/macos-canvas.css">
          <link rel="stylesheet" href="hc://app/markdown.css">
        </head>
        <body></body>
        </html>
        """
}

/// Answers `hc://app/…` with the shell and its few files, and `hc://local/…`
/// with images.
@MainActor
final class PageSchemeHandler: NSObject, WKURLSchemeHandler {
    private let assets: MarkdownAssets
    private var images: [ObjectIdentifier: Task<Void, Never>] = [:]

    init(assets: MarkdownAssets) {
        self.assets = assets
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url else { return }
        if url.host() == "local" {
            let id = ObjectIdentifier(task)
            images[id] = Task { [weak self, assets] in
                let image = await assets.image(url)
                // Without its entry the page has given it up, and an answer
                // would be an exception.
                guard let self, self.images.removeValue(forKey: id) != nil else { return }
                self.answer(task, url, image?.data, image?.mime ?? "text/plain")
            }
            return
        }
        let path = String(url.path().dropFirst())
        if url == PageShell.url {
            answer(task, url, Data(PageShell.html.utf8), "text/html; charset=utf-8")
        } else if url.host() == "app", let mime = PageShell.files[path] {
            answer(task, url, assets.file(path), mime)
        } else {
            answer(task, url, nil, "text/plain")
        }
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        images.removeValue(forKey: ObjectIdentifier(task))?.cancel()
    }

    private func answer(_ task: any WKURLSchemeTask, _ url: URL, _ data: Data?, _ mime: String) {
        let response = HTTPURLResponse(
            url: url,
            statusCode: data == nil ? 404 : 200,
            httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": mime, "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff"]
        )
        if let response { task.didReceive(response) }
        task.didReceive(data ?? Data())
        task.didFinish()
    }
}
