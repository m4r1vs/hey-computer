import Foundation
@preconcurrency import WebKit

/// Answers a page that is made into a PDF with the font of its formulas (`hc://app/fonts/…`) and with
/// local images (`hc://local/…`).
@MainActor
final class ExportSchemeHandler: NSObject, WKURLSchemeHandler {
    private nonisolated static let maxLocalImageBytes = 50 * 1024 * 1024

    private weak var appState: AppState?
    private var activeTasks: [ObjectIdentifier: Task<Void, Never>] = [:]
    private var stoppedTasks: Set<ObjectIdentifier> = []

    init(appState: AppState) {
        self.appState = appState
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

        let assetsDir = appState?.bootFlags.assetsDir
        guard trimmed.hasPrefix("fonts/"), let assetURL = AssetResolver.resolveAsset(relativePath: trimmed, bootAssetsDir: assetsDir),
              let data = try? Data(contentsOf: assetURL)
        else {
            respond(task, taskId: taskId, url: url, status: 404, mime: "text/plain; charset=utf-8", data: Data())
            return
        }

        respond(task, taskId: taskId, url: url, status: 200, mime: "font/otf", data: data)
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
                    imageData = await Self.localFile(atPath: filePath)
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

    static func localFile(atPath path: String) async -> Data? {
        await Task.detached(priority: .userInitiated) { readBoundedFile(atPath: path, maxBytes: maxLocalImageBytes) }.value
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
