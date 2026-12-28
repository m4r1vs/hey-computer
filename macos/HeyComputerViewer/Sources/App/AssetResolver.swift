import Foundation
import ViewerShared

/// Finds the files of `assets/`.
enum AssetResolver {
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
                if FileManager.default.fileExists(atPath: candidate.appendingPathComponent("copy.json").path) {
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

    /// How code looks in a card.
    static func codeColors(bootAssetsDir: String?) -> CodeColors {
        resolveAsset(relativePath: "code.json", bootAssetsDir: bootAssetsDir)
            .flatMap { try? CodeColors(data: Data(contentsOf: $0)) } ?? CodeColors()
    }

    /// Canonical shared copy from `assets/copy.json`.
    static func sharedCopyData(bootAssetsDir: String?) -> Data? {
        resolveAsset(relativePath: "copy.json", bootAssetsDir: bootAssetsDir).flatMap { try? Data(contentsOf: $0) }
    }
}
