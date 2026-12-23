import AppKit
import Foundation
import Observation
import SwiftUI
import ViewerShared

public enum ThemePreference: String, CaseIterable, Codable, Identifiable, Sendable {
    case auto
    case light
    case dark

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .auto: return "Auto"
        case .light: return "Light"
        case .dark: return "Dark"
        }
    }
}

public struct FlexokiSurfacePalette: Equatable, Sendable {
    public let backgroundHex: String
    public let surfaceHex: String
    public let inkHex: String
    public let mutedHex: String
    public let accent: WallpaperPalette

    public static let light = FlexokiSurfacePalette(
        backgroundHex: "#FFFCF0",
        surfaceHex: "#F2F0E5",
        inkHex: "#100F0F",
        mutedHex: "#6F6E69",
        accent: WallpaperPalette(
            primaryHex: "#205ea6",
            secondaryHex: "#24837b",
            primaryRgb: "32, 94, 166",
            secondaryRgb: "36, 131, 123",
            onPrimaryHex: "#FFFCF0"
        )
    )

    public static let dark = FlexokiSurfacePalette(
        backgroundHex: "#100F0F",
        surfaceHex: "#1C1B1A",
        inkHex: "#CECDC3",
        mutedHex: "#878580",
        accent: WallpaperPalette(
            primaryHex: "#4385be",
            secondaryHex: "#3aa99f",
            primaryRgb: "67, 133, 190",
            secondaryRgb: "58, 169, 159",
            onPrimaryHex: "#100F0F"
        )
    )
}

/// Strictly follows macOS system appearance (Automatic Light / Dark) with Flexoki
/// surfaces and optional wallpaper/boot accent palettes.
@MainActor
@Observable
public final class ThemeManager {
    /// Always `.auto`: the viewer strictly follows macOS system appearance and never
    /// persists or applies a manual light/dark override.
    public var preference: ThemePreference {
        get { .auto }
        set {
            // Intentionally locked to system appearance; refresh instead of overriding.
            _ = newValue
            refreshSystemAppearance()
        }
    }

    public private(set) var systemDark: Bool
    public private(set) var customPalette: WallpaperPalette?

    /// Invoked whenever system appearance or palette changes so `AppState` dispatches
    /// updated `theme_changed` and `palette_changed` payloads into `CanvasWebView`.
    public var onThemeChanged: ((_ themePayload: [String: AnyCodable], _ palettePayload: [String: AnyCodable]) -> Void)?

    private var appearanceObservation: NSKeyValueObservation?
    private var distributedObserver: NSObjectProtocol?
    private var paletteFileSource: (any DispatchSourceFileSystemObject)?

    public init() {
        self.systemDark = Self.detectSystemDark(preferAppearance: true)
        self.customPalette = Self.loadLocalPaletteFile()
    }

    public var isDark: Bool {
        systemDark
    }

    public var resolvedTheme: String {
        systemDark ? "dark" : "light"
    }

    public var surfacePalette: FlexokiSurfacePalette {
        systemDark ? .dark : .light
    }

    public var effectivePalette: WallpaperPalette {
        customPalette ?? surfacePalette.accent
    }

    /// Always `nil` so SwiftUI inherits macOS system Light / Dark mode natively.
    public var preferredColorScheme: ColorScheme? {
        nil
    }

    /// No-op kept for source compatibility; refreshes system appearance immediately.
    public func cycleTheme() {
        refreshSystemAppearance()
    }

    /// Sync directly from SwiftUI `@Environment(\.colorScheme)` updates so WebKit
    /// canvas prose and Liquid Glass chrome flip together on the exact same frame.
    public func syncSystemColorScheme(_ colorScheme: ColorScheme) {
        let nextDark = (colorScheme == .dark)
        let nextPalette = Self.loadLocalPaletteFile()
        let paletteChanged = nextPalette != nil && nextPalette != customPalette
        if paletteChanged {
            customPalette = nextPalette
        }
        if nextDark != systemDark {
            systemDark = nextDark
        }
        notifyThemeChanged()
    }

    public func applyBootPalette(_ bootPalette: WallpaperPalette?, systemDarkOverride: Bool? = nil) {
        var changed = false
        if let bootPalette, bootPalette != customPalette {
            customPalette = bootPalette
            changed = true
        }
        if let override = systemDarkOverride, override != systemDark {
            systemDark = override
            changed = true
        }
        if changed {
            notifyThemeChanged()
        }
    }

    public func setCustomAccent(primaryRgb: String, secondaryRgb: String? = nil) {
        guard let (pr, pg, pb) = WallpaperPalette.parseRgbTriplet(primaryRgb) else { return }
        let (sr, sg, sb) = secondaryRgb.flatMap(WallpaperPalette.parseRgbTriplet) ?? (pr, pg, pb)
        customPalette = WallpaperPalette(
            primaryHex: String(format: "#%02x%02x%02x", pr, pg, pb),
            secondaryHex: String(format: "#%02x%02x%02x", sr, sg, sb),
            primaryRgb: "\(pr), \(pg), \(pb)",
            secondaryRgb: "\(sr), \(sg), \(sb)",
            onPrimaryHex: WallpaperPalette.onPrimaryHex(forRgb: primaryRgb)
        )
        notifyThemeChanged()
    }

    /// Exact `theme_changed` payload consumed by `assets/canvas.js`.
    public func themeChangedPayload() -> [String: AnyCodable] {
        [
            "type": .string("theme_changed"),
            "theme": .string(ThemePreference.auto.rawValue),
            "resolvedTheme": .string(resolvedTheme),
            "systemDark": .bool(systemDark),
        ]
    }

    /// Exact `palette_changed` payload consumed by `assets/canvas.js`.
    public func paletteChangedPayload() -> [String: AnyCodable] {
        let p = effectivePalette
        return [
            "type": .string("palette_changed"),
            "primaryHex": .string(p.primaryHex),
            "secondaryHex": .string(p.secondaryHex),
            "primaryRgb": .string(p.primaryRgb),
            "secondaryRgb": .string(p.secondaryRgb),
            "onPrimaryHex": .string(p.onPrimaryHex),
        ]
    }

    public func startObservingSystemAppearance() {
        stopObserving()

        if let app = NSApp {
            appearanceObservation = app.observe(\.effectiveAppearance, options: [.new]) { [weak self] _, _ in
                Task { @MainActor [weak self] in
                    self?.refreshSystemAppearance(preferAppearance: true)
                }
            }
        }

        distributedObserver = DistributedNotificationCenter.default().addObserver(
            forName: NSNotification.Name("AppleInterfaceThemeChangedNotification"),
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                // AppleInterfaceStyle updates immediately in UserDefaults on this notification,
                // while NSApp.effectiveAppearance updates on the next run-loop turn.
                self?.refreshSystemAppearance(preferAppearance: false)
                try? await Task.sleep(for: .milliseconds(50))
                self?.refreshSystemAppearance(preferAppearance: true)
            }
        }

        watchPaletteFile()
    }

    /// Follows wallpaper changes. The script that writes the file truncates it first, so it is read
    /// a moment after the event, and watched anew in case it was replaced instead.
    private func watchPaletteFile() {
        paletteFileSource?.cancel()
        paletteFileSource = nil
        let descriptor = open(Self.localPaletteURL.path, O_EVTONLY)
        guard descriptor >= 0 else { return }
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: descriptor,
            eventMask: [.write, .extend, .delete, .rename],
            queue: .main
        )
        source.setEventHandler { [weak self] in
            Task { @MainActor [weak self] in
                self?.paletteFileSource?.cancel()
                try? await Task.sleep(for: .milliseconds(200))
                guard let self, self.paletteFileSource != nil else { return }
                self.watchPaletteFile()
                self.refreshSystemAppearance()
            }
        }
        source.setCancelHandler { close(descriptor) }
        paletteFileSource = source
        source.resume()
    }

    public func stopObserving() {
        paletteFileSource?.cancel()
        paletteFileSource = nil
        appearanceObservation?.invalidate()
        appearanceObservation = nil
        if let token = distributedObserver {
            DistributedNotificationCenter.default().removeObserver(token)
            distributedObserver = nil
        }
    }

    public func refreshSystemAppearance(preferAppearance: Bool = true) {
        let nextDark = Self.detectSystemDark(preferAppearance: preferAppearance)
        let nextPalette = Self.loadLocalPaletteFile()
        let paletteChanged = nextPalette != nil && nextPalette != customPalette
        if paletteChanged {
            customPalette = nextPalette
        }
        if nextDark != systemDark || paletteChanged {
            systemDark = nextDark
            notifyThemeChanged()
        }
    }

    private func notifyThemeChanged() {
        onThemeChanged?(themeChangedPayload(), paletteChangedPayload())
    }

    public static func detectSystemDark(preferAppearance: Bool = true) -> Bool {
        if preferAppearance, let app = NSApp {
            let match = app.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua])
            if match == .darkAqua {
                return true
            }
            if match == .aqua {
                return false
            }
        }
        let style = UserDefaults.standard.string(forKey: "AppleInterfaceStyle") ?? ""
        return style.caseInsensitiveCompare("Dark") == .orderedSame
    }

    private static let localPaletteURL = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
        .appendingPathComponent(".theme/palette.json")

    private static func loadLocalPaletteFile() -> WallpaperPalette? {
        guard let data = try? Data(contentsOf: localPaletteURL) else { return nil }
        return try? JSONDecoder().decode(WallpaperPalette.self, from: data)
    }
}
