import AppKit
@testable import HeyComputerViewer
import SwiftUI
@testable import ViewerCards
@testable import ViewerShared
import XCTest

/// Never with the palette of this machine.
@MainActor
final class ThemeTests: XCTestCase {
    private var folder: URL!
    private var file: URL { folder.appendingPathComponent(".theme/palette.json") }

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("hc-theme-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: folder)
    }

    /// As the script of the wallpaper writes it.
    static func palette(_ rgb: String) -> Data {
        let parts = rgb.split(separator: ",").compactMap { UInt8($0.trimmingCharacters(in: .whitespaces)) }
        let hex = String(format: "#%02X%02X%02X", parts[0], parts[1], parts[2])
        return Data(##"{"primary_hex": "\##(hex)", "secondary_hex": "#112233", "primary_rgb": "\##(rgb)", "secondary_rgb": "17, 34, 51"}"##.utf8)
    }

    private func until(_ theme: ThemeManager, is rgb: String, line: UInt = #line) async throws {
        let end = Date(timeIntervalSinceNow: 5)
        while theme.effectivePalette.primaryRgb != rgb, Date.now < end { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertEqual(theme.effectivePalette.primaryRgb, rgb, line: line)
    }

    func testThePaletteIsFollowedFromWhenItAppears() async throws {
        let theme = ThemeManager(paletteFile: file)
        var changes = 0
        theme.onThemeChanged = { changes += 1 }
        theme.startObservingSystemAppearance()
        defer { theme.stopObserving() }
        XCTAssertEqual(theme.effectivePalette, theme.surfacePalette.accent)

        // Neither the file nor its folder is there at first.
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try await Task.sleep(for: .milliseconds(400))
        try Self.palette("120, 20, 25").write(to: file)
        try await until(theme, is: "120, 20, 25")
        XCTAssertEqual(theme.accent, Color(red: 120 / 255, green: 20 / 255, blue: 25 / 255))
        XCTAssertGreaterThan(changes, 0)

        // Written in place, put in its place, and taken away for a while.
        let handle = try FileHandle(forWritingTo: file)
        try handle.truncate(atOffset: 0)
        try handle.write(contentsOf: Self.palette("240, 210, 40"))
        try handle.close()
        try await until(theme, is: "240, 210, 40")
        try await Task.sleep(for: .milliseconds(300))
        try Self.palette("128, 128, 128").write(to: file, options: .atomic)
        try await until(theme, is: "128, 128, 128")
        try await Task.sleep(for: .milliseconds(300))
        try FileManager.default.removeItem(at: file)
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(theme.effectivePalette.primaryRgb, "128, 128, 128", "the last one stays")
        try Self.palette("129, 145, 63").write(to: file)
        try await until(theme, is: "129, 145, 63")
    }

    func testAPaletteWithoutAColorIsNone() throws {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(##"{"primary_hex": "a", "secondary_hex": "b", "primary_rgb": "c", "secondary_rgb": "d"}"##.utf8).write(to: file)
        let theme = ThemeManager(paletteFile: file)
        XCTAssertEqual(theme.effectivePalette, theme.surfacePalette.accent)
    }

    func testLinksOfPagesCanBeRead() throws {
        for rgb in ["129, 145, 63", "120, 20, 25", "240, 210, 40", "128, 128, 128"] {
            for isDark in [false, true] {
                let parts = rgb.split(separator: ",").compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }
                let words = AccentText.rgb(of: Color(red: parts[0] / 255, green: parts[1] / 255, blue: parts[2] / 255), isDark: isDark)
                let (red, green, blue) = try XCTUnwrap(WallpaperPalette.parseRgbTriplet(words))
                let own = Color(red: Double(red) / 255, green: Double(green) / 255, blue: Double(blue) / 255)
                    .resolve(in: EnvironmentValues()).luminance
                let paper = FlexokiPalette.paperBackground(isDark: isDark).resolve(in: EnvironmentValues()).luminance
                XCTAssertGreaterThanOrEqual((max(own, paper) + 0.05) / (min(own, paper) + 0.05), 4.5, "\(rgb) \(isDark) \(words)")
            }
        }
    }
}
