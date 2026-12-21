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
        guard let (pr, pg, pb) = Self.parseRgbTriplet(primaryRgb) else { return }
        let (sr, sg, sb) = secondaryRgb.flatMap(Self.parseRgbTriplet) ?? (pr, pg, pb)
        let onPrimary = Self.relativeLuminance(r: pr, g: pg, b: pb) > 0.179 ? "#100F0F" : "#FFFCF0"
        customPalette = WallpaperPalette(
            primaryHex: String(format: "#%02x%02x%02x", pr, pg, pb),
            secondaryHex: String(format: "#%02x%02x%02x", sr, sg, sb),
            primaryRgb: "\(pr), \(pg), \(pb)",
            secondaryRgb: "\(sr), \(sg), \(sb)",
            onPrimaryHex: onPrimary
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
    }

    public func stopObserving() {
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

    private static func loadLocalPaletteFile() -> WallpaperPalette? {
        let url = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
            .appendingPathComponent(".theme/palette.json")
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(WallpaperPalette.self, from: data)
    }

    private static func parseRgbTriplet(_ raw: String) -> (UInt8, UInt8, UInt8)? {
        let parts = raw.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        guard parts.count == 3,
              let r = UInt8(parts[0]),
              let g = UInt8(parts[1]),
              let b = UInt8(parts[2])
        else {
            return nil
        }
        return (r, g, b)
    }

    private static func srgbChannelLinear(_ c: UInt8) -> Double {
        let v = Double(c) / 255.0
        if v <= 0.04045 {
            return v / 12.92
        }
        return pow((v + 0.055) / 1.055, 2.4)
    }

    private static func relativeLuminance(r: UInt8, g: UInt8, b: UInt8) -> Double {
        0.2126 * srgbChannelLinear(r)
            + 0.7152 * srgbChannelLinear(g)
            + 0.0722 * srgbChannelLinear(b)
    }
}
