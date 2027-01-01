import AppKit
@testable import HeyComputerViewer
import SwiftUI
import ViewerCards
@testable import ViewerConversation
@testable import ViewerLook
@testable import ViewerShared
import XCTest

/// Film strips of the face and the wave of a composer, whose time is the test's:
///
/// ```sh
/// HC_LOOK=<folder> swift test --package-path macos/HeyComputerViewer --filter LookGallery
/// ```
///
/// Nothing can be seen, as in the `WindowGallery`.
@MainActor
final class LookGallery: XCTestCase {
    private static let accents = [
        ("olive", Color(red: 129 / 255, green: 145 / 255, blue: 63 / 255)), ("red", Color(red: 120 / 255, green: 20 / 255, blue: 25 / 255)),
        ("blue", Color(red: 70 / 255, green: 110 / 255, blue: 200 / 255)),
    ]
    private static let size = NSSize(width: 795, height: 190)

    /// What happens, and after how many seconds there is a picture.
    private static let film: [(String, WaveBar.State, [Double])] = [
        ("rest", .rest, [3, 1.5]), ("typing", .typing, [1]), ("listening", .listening, [0.4, 0.5, 0.6]),
        ("thinking", .thinking, [0.06, 0.1, 0.09, 0.09, 0.09, 0.09, 0.09, 0.14, 0.3, 1.2, 1]), ("step", .thinking, [0.1, 0.2, 0.3]),
        ("question", .question, [0.06, 0.12, 0.1, 0.1, 0.1, 0.1, 0.16, 0.8]), ("thinking-again", .thinking, [1.5]),
        ("answer", .answer, [0.2, 0.1, 0.1, 0.1, 0.1, 0.3, 1]), ("stopped", .stopped, [0.6]), ("rest-again", .rest, [3]),
    ]

    func testDrawTheStrips() async throws {
        guard let path = ProcessInfo.processInfo.environment["HC_LOOK"] else { throw XCTSkip("set HC_LOOK to a folder") }
        let folder = URL(fileURLWithPath: path)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        NSApplication.shared.setActivationPolicy(.prohibited)
        object_setClass(NSApplication.shared, WindowGallery.FrontApp.self)
        PictureClock.isStopped = true
        defer { PictureClock.isStopped = false }
        for (name, accent) in Self.accents {
            for isDark in [false, true] {
                for isOnPaper in name == "olive" ? [true, false] : [false] {
                    let strip = try await strip(accent, isDark: isDark, isOnPaper: isOnPaper)
                    try strip.write(to: folder.appendingPathComponent("strip-\(isOnPaper ? "paper" : "desk")-\(isDark ? "dark" : "light")-\(name).jpg"))
                }
            }
        }
    }

    /// The face alone, as others use it.
    func testDrawTheMoods() async throws {
        guard let path = ProcessInfo.processInfo.environment["HC_LOOK"] else { throw XCTSkip("set HC_LOOK to a folder") }
        NSApplication.shared.setActivationPolicy(.prohibited)
        object_setClass(NSApplication.shared, WindowGallery.FrontApp.self)
        let moods: [Mood] = [.asleep, .calm, .reading, .listening, .asking, .braced, .surprised, .happy, .beaming, .offended, .sulking, .puzzled, .rueful, .thinking, .speaking]
        for isDark in [false, true] {
            let window = open(
                VStack(spacing: 12) {
                    HStack(spacing: 8) { ForEach(moods.prefix(8), id: \.self) { ComputerFace(size: 84, mood: $0, level: 0.6, accent: .orange) } }
                    HStack(spacing: 20) { ForEach(moods.dropFirst(8), id: \.self) { ComputerFace(size: 52, mood: $0, level: 0.6, accent: .orange) }; ComputerFace(size: 20, accent: nil) }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity).background { OverlayTests.behind(isDark) },
                isDark: isDark
            )
            defer { window.close() }
            try await Task.sleep(for: .milliseconds(1500))
            let bitmap = NSBitmapImageRep(cgImage: try XCTUnwrap(WindowGallery.compose(window)))
            try XCTUnwrap(bitmap.representation(using: .jpeg, properties: [.compressionFactor: 0.8]))
                .write(to: URL(fileURLWithPath: path).appendingPathComponent("moods-\(isDark ? "dark" : "light").jpg"))
        }
    }

    private func strip(_ accent: Color, isDark: Bool, isOnPaper: Bool) async throws -> Data {
        let stage = ComposerStage(), state = AppState(isPrompt: !isOnPaper)
        let window = open(
            FloatingComposerView(appState: state, stage: stage) { _ in }
                .background { ComposerFace(stage, accent: accent, isOnPaper: isOnPaper).padding(.top, -WaveBar.room) }
                .padding(20).frame(maxHeight: .infinity, alignment: .bottom)
                .background { if isOnPaper { WindowGlass(isDark: isDark) } else { OverlayTests.behind(isDark) } }
                .themeColor(accent),
            isDark: isDark
        )
        defer { window.close() }
        try await Task.sleep(for: .milliseconds(500))
        var pictures: [(String, CGImage)] = []
        for (name, next, times) in Self.film {
            if name == "step" { stage.step() }
            stage.level = { 0.5 + 0.5 * sin(stage.bar.face.now * 9) }
            stage.show(next)
            var passed = 0.0
            for time in times {
                // In the steps of a screen, or the surface would be told of a voice only once.
                for _ in 0..<Int((time * 60).rounded()) { stage.advance(1 / 60) }
                passed += time
                try await Task.sleep(for: .milliseconds(60))
                pictures.append((String(format: "%@ %.2f", name, passed), try XCTUnwrap(WindowGallery.compose(window))))
            }
        }
        let rows = (pictures.count + 2) / 3, size = Self.size
        let sheet = NSImage(size: NSSize(width: size.width * 3, height: size.height * CGFloat(rows)), flipped: true) { _ in
            for (index, (name, picture)) in pictures.enumerated() {
                let place = NSRect(x: CGFloat(index / rows) * size.width, y: CGFloat(index % rows) * size.height, width: size.width, height: size.height)
                NSImage(cgImage: picture, size: size).draw(in: place)
                name.draw(at: NSPoint(x: place.maxX - 150, y: place.minY + 4), withAttributes: [
                    .font: NSFont.boldSystemFont(ofSize: 15), .foregroundColor: isDark ? NSColor.white : .black,
                    .backgroundColor: isDark ? NSColor.black : .white,
                ])
            }
            return true
        }
        let bitmap = NSBitmapImageRep(cgImage: try XCTUnwrap(sheet.cgImage(forProposedRect: nil, context: nil, hints: nil)))
        return try XCTUnwrap(bitmap.representation(using: .jpeg, properties: [.compressionFactor: 0.8]))
    }

    private func open(_ view: some View, isDark: Bool) -> NSWindow {
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let frame = NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: Self.size)
        let window = WindowGallery.FarWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
        WindowGallery.window = window
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: view)
        host.sizingOptions = []
        window.contentView = host
        window.setFrame(frame, display: false)
        window.orderBack(nil)
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
        return window
    }
}
