import AppKit
import ImageIO

/// Loads the pictures of cards. Their addresses come from a model that reads
/// untrusted text, so this takes only https, also after a redirect, sends no cookies
/// and keeps none, and stops at `maxBytes`.
@MainActor
public final class CardImageLoader {
    nonisolated static let maxBytes = 8 * 1024 * 1024
    /// More than any card shows, at two pixels a point.
    nonisolated static let maxPixels = 1_200

    private let session: URLSession
    private let cache = NSCache<NSURL, NSImage>()
    private var loading: [URL: Task<NSImage?, Never>] = [:]

    public convenience init() {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 20
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        self.init(configuration)
    }

    init(_ configuration: URLSessionConfiguration) {
        session = URLSession(configuration: configuration, delegate: OnlyHTTPS(), delegateQueue: nil)
        cache.countLimit = 40
    }

    public func image(at url: URL) async -> NSImage? {
        guard url.scheme?.lowercased() == "https" else { return nil }
        if let image = cache.object(forKey: url as NSURL) { return image }
        // A card that is scrolled away and back asks again.
        let task = loading[url] ?? Task { [session] in
            guard let data = try? await Self.load(url, with: session), let picture = Self.decode(data) else { return nil }
            return NSImage(cgImage: picture, size: .zero)
        }
        loading[url] = task
        let image = await task.value
        loading[url] = nil
        if let image { cache.setObject(image, forKey: url as NSURL) }
        return image
    }

    nonisolated private static func load(_ url: URL, with session: URLSession) async throws -> Data? {
        let (bytes, response) = try await session.bytes(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200, response.expectedContentLength <= Int64(maxBytes) else {
            return nil
        }
        var data = Data()
        for try await byte in bytes {
            data.append(byte)
            if data.count > maxBytes { return nil }
        }
        return data
    }

    nonisolated static func decode(_ data: Data) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixels,
        ] as CFDictionary)
    }
}

private final class OnlyHTTPS: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest
    ) async -> URLRequest? {
        request.url?.scheme?.lowercased() == "https" ? request : nil
    }
}
