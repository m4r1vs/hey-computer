import Foundation
import Security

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
}
