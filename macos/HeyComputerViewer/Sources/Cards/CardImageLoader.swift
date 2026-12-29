import AppKit
import ImageIO
import ViewerShared

/// Loads the pictures of cards. Their addresses come from a model that reads
/// untrusted text, so this takes only https, also after a redirect, sends no cookies
/// and keeps none, and stops at `maxBytes`. The scenes are files of the app.
@MainActor
public final class CardImageLoader {
    nonisolated static let maxBytes = 8 * 1024 * 1024
    /// A small file can hold a picture that no memory is large enough for.
    nonisolated static let maxPixels = 250_000_000
    /// Of all decoded pictures that are kept.
    nonisolated static let maxCache = 96 * 1024 * 1024

    private let session: URLSession
    private let cache: NSCache<NSString, NSImage>
    private let scene: @MainActor (CardScene) -> URL?
    private var loading: [NSString: Task<NSImage?, Never>] = [:]
    private let photos: Photos

    /// Those that came from the daemon. The window and the prompt can show the same card at the same time,
    /// and its photo is large, so that they share them.
    @MainActor
    final class Photos {
        static let shared = Photos()

        fileprivate let cache: NSCache<NSString, NSImage>
        fileprivate var loading: [NSString: Task<NSImage?, Never>] = [:]
        fileprivate var etags: [NSString: String] = [:]

        init(cache: NSCache<NSString, NSImage> = NSCache()) {
            self.cache = cache
            cache.totalCostLimit = CardImageLoader.maxCache
        }
    }

    /// `scene` finds the file of one.
    public convenience init(scene: @escaping @MainActor (CardScene) -> URL? = { _ in nil }) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 20
        // The one above begins again with every byte.
        configuration.timeoutIntervalForResource = 30
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        self.init(configuration, scene: scene)
    }

    init(
        _ configuration: URLSessionConfiguration, cache: NSCache<NSString, NSImage> = NSCache(), photos: Photos = .shared,
        scene: @escaping @MainActor (CardScene) -> URL? = { _ in nil }
    ) {
        self.scene = scene
        self.cache = cache
        self.photos = photos
        session = URLSession(configuration: configuration, delegate: OnlyHTTPS(), delegateQueue: nil)
        cache.totalCostLimit = Self.maxCache
    }

    public func image(at url: URL) async -> NSImage? {
        let file = CardScene(address: url.absoluteString).flatMap(scene)
        guard file != nil || url.scheme?.lowercased() == "https" else { return nil }
        let size = PictureSize.wanted, key = size.key(url)
        if let image = cache.object(forKey: key) { return image }
        // A card that is scrolled away and back asks again.
        let task = loading[key] ?? Task { [session, cache] in
            let loaded = if let file { await Self.read(file, as: size) } else { try? await Self.load(url, as: size, with: session) }
            guard let picture = loaded else { return nil }
            let image = NSImage(cgImage: picture, size: .zero)
            cache.setObject(image, forKey: key, cost: picture.bytesPerRow * picture.height)
            return image
        }
        loading[key] = task
        let image = await task.value
        loading[key] = nil
        return image
    }

    /// A photo that only the daemon has. `ask` gets the `etag` of the one that is still here, and gives
    /// the `data` of the reply.
    public func stored(at url: URL, ask: @escaping @MainActor (_ etag: String?) async throws -> AnyCodable?) async -> NSImage? {
        let size = PictureSize.wanted, key = size.key(url)
        let task = photos.loading[key] ?? Task { [photos] in
            let cache = photos.cache, kept = cache.object(forKey: key), etag = kept == nil ? nil : photos.etags[key]
            // A lost connection takes away no photo that is here.
            guard let reply = try? await ask(etag), let outcome = reply["outcome"]?.stringValue else { return kept }
            if outcome == "unchanged", let kept { return kept }
            guard outcome == "sent", let text = reply["dataBase64"]?.stringValue, let picture = await Self.read(base64: text, as: size) else {
                cache.removeObject(forKey: key)
                return nil
            }
            let image = NSImage(cgImage: picture, size: .zero)
            cache.setObject(image, forKey: key, cost: picture.bytesPerRow * picture.height)
            photos.etags[key] = reply["etag"]?.stringValue
            return image
        }
        photos.loading[key] = task
        let image = await task.value
        photos.loading[key] = nil
        return image
    }

    nonisolated private static func read(base64 text: String, as size: PictureSize) async -> CGImage? {
        Data(base64Encoded: text).flatMap { decode($0, as: size) }
    }

    /// Decodes it too, which can take half a second, and so has no place on the main thread.
    nonisolated private static func load(_ url: URL, as size: PictureSize, with session: URLSession) async throws -> CGImage? {
        let (bytes, response) = try await session.bytes(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200, response.expectedContentLength <= Int64(maxBytes) else {
            return nil
        }
        var data = Data()
        for try await byte in bytes {
            data.append(byte)
            if data.count > maxBytes { return nil }
        }
        return decode(data, as: size)
    }

    nonisolated private static func read(_ file: URL, as size: PictureSize) async -> CGImage? {
        (try? Data(contentsOf: file)).flatMap { decode($0, as: size) }
    }

    nonisolated static func decode(_ data: Data, as size: PictureSize) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let facts = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = facts[kCGImagePropertyPixelWidth] as? Int, let height = facts[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0, width <= maxPixels / height
        else { return nil }
        // From the fifth on, a picture is turned by a quarter.
        let isTurned = (facts[kCGImagePropertyOrientation] as? Int ?? 1) > 4
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: isTurned ? size.longerSide(of: height, width) : size.longerSide(of: width, height),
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
