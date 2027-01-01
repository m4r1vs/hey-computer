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
/// surfaces and the colors of the wallpaper, if there are any.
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

    /// Whenever the appearance of the system or the palette changes.
    public var onThemeChanged: (() -> Void)?

    private var appearanceObservation: NSKeyValueObservation?
    private var distributedObserver: NSObjectProtocol?
    private var paletteFileSource: (any DispatchSourceFileSystemObject)?

    private let paletteFile: URL

    /// Another file is for tests.
    public init(paletteFile: URL = ThemeManager.wallpaperPalette) {
        self.paletteFile = paletteFile
        self.systemDark = Self.detectSystemDark(preferAppearance: true)
        self.customPalette = Self.palette(in: paletteFile)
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

    /// The theme color of the app: the first of the palette, and never the accent of the system.
    public var accent: Color { Self.color(effectivePalette.primaryRgb) ?? Self.color(surfacePalette.accent.primaryRgb) ?? .black }

    /// For a question of Computer and the count of those that wait, and for nothing else. The palette may
    /// name one. Until it does, it is the theme color.
    public var needsYou: Color { effectivePalette.needsYouRgb.flatMap(Self.color) ?? accent }

    private static func color(_ rgb: String) -> Color? {
        WallpaperPalette.parseRgbTriplet(rgb).map { Color(red: Double($0) / 255, green: Double($1) / 255, blue: Double($2) / 255) }
    }

    /// Always `nil` so SwiftUI inherits macOS system Light / Dark mode natively.
    public var preferredColorScheme: ColorScheme? {
        nil
    }

    /// No-op kept for source compatibility; refreshes system appearance immediately.
    public func cycleTheme() {
        refreshSystemAppearance()
    }

    /// Sync directly from SwiftUI `@Environment(\.colorScheme)` updates so the text of answers
    /// and Liquid Glass chrome flip together on the exact same frame.
    public func syncSystemColorScheme(_ colorScheme: ColorScheme) {
        let nextDark = (colorScheme == .dark)
        let nextPalette = Self.palette(in: paletteFile)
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
    /// a moment after the event, and watched anew in case it was replaced instead. While there is no
    /// file, the nearest folder that exists is watched for it.
    private func watchPaletteFile() {
        paletteFileSource?.cancel()
        paletteFileSource = nil
        var watched = paletteFile
        var descriptor = open(watched.path, O_EVTONLY)
        while descriptor < 0, watched.path != "/" {
            watched.deleteLastPathComponent()
            descriptor = open(watched.path, O_EVTONLY)
        }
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
        // It can have come just before the folder was watched.
        if watched != paletteFile, FileManager.default.isReadableFile(atPath: paletteFile.path) { watchPaletteFile() }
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
        let nextPalette = Self.palette(in: paletteFile)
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
        onThemeChanged?()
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

    /// That of the system, which the scripts of the wallpaper write.
    public static let wallpaperPalette = URL(fileURLWithPath: NSHomeDirectory(), isDirectory: true)
        .appendingPathComponent(".theme/palette.json")

    private static func palette(in file: URL) -> WallpaperPalette? {
        guard let data = try? Data(contentsOf: file),
              let palette = try? JSONDecoder().decode(WallpaperPalette.self, from: data), palette.primary != nil
        else { return nil }
        return palette
    }
}

private extension WallpaperPalette {
    var primary: (UInt8, UInt8, UInt8)? { Self.parseRgbTriplet(primaryRgb) }
}
