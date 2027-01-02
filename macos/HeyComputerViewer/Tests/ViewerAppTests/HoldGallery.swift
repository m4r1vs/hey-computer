import AppKit
@testable import HeyComputerViewer
import os
import SwiftUI
@testable import ViewerConversation
@testable import ViewerLook
@testable import ViewerMarkdown
@testable import ViewerShared
@testable import ViewerVoice
import XCTest

/// Film strips of the key, from the menu bar to the answer, whose time is the test's:
///
/// ```sh
/// HC_LOOK=<folder> HC_SCRATCH_BINARY=<hey-computer> swift test --package-path macos/HeyComputerViewer --filter HoldGallery
/// ```
///
/// Nothing can be seen, as in the `WindowGallery`.
@MainActor
final class HoldGallery: XCTestCase {
    private static let size = NSSize(width: 1440, height: 560), bar: CGFloat = 39, icon = CGPoint(x: 1130, y: 19.5)
    private static let answer = "Take one with you. It is dry until ten, and **light rain** comes in from the west after that.\n\nThe wind stays below twenty."

    private var daemon: ScratchDaemon!
    private var state: AppState!
    private var scene: PromptScene!
    private var voice: VoiceController!
    private var window: NSWindow!
    private var pictures: [(String, CGImage)] = []
    private var time = 0.0

    override func setUp() async throws {
        guard ProcessInfo.processInfo.environment["HC_LOOK"] != nil else { throw XCTSkip("set HC_LOOK to a folder") }
        daemon = try ScratchDaemon(script: ["turns": [
            ["match": "umbrella", "steps": [["sleep_ms": 2500], ["chunk": Self.answer]]],
        ], "default": ["echo"]])
        try await daemon.start()
        NSApplication.shared.setActivationPolicy(.prohibited)
        object_setClass(NSApplication.shared, WindowGallery.FrontApp.self)
        PictureClock.isStopped = true
    }

    override func tearDown() async throws {
        PictureClock.isStopped = false
        window?.close()
        await state?.bridge.stop()
        if let daemon {
            await daemon.stop()
            daemon.remove()
        }
    }

    func testDrawAHold() async throws {
        for isDark in [false, true] {
            try await open(isDark: isDark)
            tell(.down)
            scene.listen()
            try await film("held", 0.75, every: 0.05)
            let words = ["Do I", "Do I need an", "Do I need an umbrella", "Do I need an umbrella for the fireworks"]
            for (index, text) in words.enumerated() {
                tell(.words(final: index > 1 ? "Do I need" : "", live: index > 1 ? String(text.dropFirst(10)) : text))
                try await film("words", 0.3, every: 0.15)
            }
            tell(.up(.speech))
            scene.open(isQuick: false)
            tell(.text("Do I need an umbrella for the fireworks tonight?"))
            try await film("released", 0.6, every: 0.05)
            scene.forgetWords()
            Task { await state.sendPrompt(spoken: "Do I need an umbrella for the fireworks tonight?") }
            try await film("sent", 0.8, every: 0.1)
            for _ in 0..<400 where !state.isAnswering && state.isStreaming || !state.hasThread { try await film(nil, 0.03, every: 1) }
            try await film("answer", 1.2, every: 0.1)
            leave()
            try await film("closed", 1.2, every: 0.1)
            try write("hold-\(isDark ? "dark" : "light")")
        }
    }

    func testDrawTheOtherEnds() async throws {
        for isDark in [false, true] {
            try await open(isDark: isDark)
            tell(.down)
            scene.listen()
            try await film("tap", 0.1, every: 0.05)
            tell(.up(.tap))
            scene.open(isQuick: true)
            try await film("opens", 0.7, every: 0.05)
            leave()
            try await film("closes", 0.9, every: 0.1)
            tell(.down)
            scene.listen()
            tell(.words(final: "", live: "Call the"))
            try await film("said", 0.9, every: 0.3)
            tell(.cancelled)
            leave(sulks: true)
            try await film("escape", 0.6, every: 0.1)
            tell(.down)
            scene.listen()
            try await film("held", 0.6, every: 0.3)
            tell(.failed(.transcription))
            Task { await scene.say(state.copy.voice.failed) }
            try await film("failed", 0.6, every: 0.2)
            try write("ends-\(isDark ? "dark" : "light")")
        }
    }

    /// At rest, at work and with a question, eight times as large.
    func testDrawTheFaceInTheMenuBar() throws {
        for isDark in [false, true] {
            try XCTUnwrap(NSAppearance(named: isDark ? .darkAqua : .aqua)).performAsCurrentDrawingAppearance {
                var faces: [NSImage] = []
                for mood in [Mood.calm, .thinking, .asking] {
                    var face = Face(seed: 11, idle: .seated)
                    (face.size, face.mood) = (27, mood)
                    for _ in 0..<60 { face.advance(1 / 30) }
                    faces.append(MenuBarItem.picture(FacePicture(face, size: 27).eyes, needsUser: mood == .asking))
                }
                let sheet = NSImage(size: NSSize(width: 720, height: 176), flipped: false) { all in
                    (isDark ? NSColor(white: 0.15, alpha: 1) : NSColor(white: 0.93, alpha: 1)).setFill()
                    all.fill()
                    for (index, face) in faces.enumerated() { face.draw(in: NSRect(x: 240 * index, y: 0, width: 240, height: 176)) }
                    return true
                }
                guard let picture = sheet.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return XCTFail("no picture") }
                pictures = [("rest, work, question", picture)]
            }
            let folder = URL(fileURLWithPath: ProcessInfo.processInfo.environment["HC_LOOK"]!)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try XCTUnwrap(NSBitmapImageRep(cgImage: pictures[0].1).representation(using: .png, properties: [:]))
                .write(to: folder.appendingPathComponent("menubar-\(isDark ? "dark" : "light").png"))
        }
    }

    private func tell(_ what: HoldEvent.What) {
        if what == .down { (hold, isBack) = (hold + 1, .infinity) }
        voice.hold.take(HoldEvent(id: hold, what: what))
    }

    private var hold = 0

    /// When the face is in the menu bar again, as the `PromptController` has it.
    private var isBack = 0.0

    private func leave(sulks: Bool = false) { isBack = time + scene.close(hasAnswer: state.hasThread, sulks: sulks) }

    /// As it goes at 60 pictures a second. What SwiftUI moves has the time of the clock.
    private func film(_ name: String?, _ seconds: Double, every: Double) async throws {
        var passed = 0.0
        while passed < seconds - 0.001 {
            let step = min(every, seconds - passed)
            for _ in 0..<Int((step * 60).rounded()) {
                time += 1 / 60
                if voice.hold.isHeld { tell(.level(max(0, 0.5 + 0.5 * sin(time * 9)))) }
                scene.stage.advance(1 / 60)
            }
            passed += step
            try await Task.sleep(for: .milliseconds(name == nil ? 30 : 60))
            if let name { pictures.append((String(format: "%@ %.2f", name, passed), try XCTUnwrap(WindowGallery.compose(window)))) }
        }
    }

    private func open(isDark: Bool) async throws {
        window?.close()
        await state?.bridge.stop()
        (pictures, time, isBack) = ([], 0, 0)
        state = AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ), isPrompt: true)
        state.conversation.view.pool.onCreate = OverlayTests.letItPaint
        await state.boot()
        voice = VoiceController(
            window: AppState(), prompt: state, surroundings: .init(places: { (nil, nil) }, show: { _ in }, settle: {}, hasKeyboard: { true }, explain: { _ in }),
            settings: .standard, source: ReadySource(), makeEar: { ToldEar(.init(initialState: "")) }, voice: SilentVoice()
        )
        scene = PromptScene()
        (scene.roof, scene.icon) = (Self.bar, Self.icon)
        state.themeManager.syncSystemColorScheme(isDark ? .dark : .light)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let frame = NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: Self.size)
        let window = WindowGallery.FarWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
        WindowGallery.window = window
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.hasShadow = false
        window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: PromptView(appState: state, scene: scene).background { Behind(isDark: isDark) { [unowned self] in time >= isBack } })
        host.sizingOptions = []
        window.contentView = host
        window.setFrame(frame, display: false)
        window.orderBack(nil)
        precondition(!NSScreen.screens.contains { $0.frame.intersects(window.frame) }, "the window could be seen")
        self.window = window
        try await Task.sleep(for: .milliseconds(600))
    }

    /// Another app, and the menu bar with the item, whose face is in the prompt as soon as that is there.
    private struct Behind: View {
        let isDark: Bool
        let hasFace: () -> Bool

        var body: some View {
            OverlayTests.behind(isDark)
                .overlay(alignment: .top) {
                    Rectangle().fill((isDark ? Color.black : .white).opacity(0.35)).frame(height: HoldGallery.bar)
                        .overlay(alignment: .topLeading) {
                            TimelineView(.periodic(from: .now, by: 0.02)) { _ in
                                Image(nsImage: MenuBarItem.picture(hasFace() ? SmallFace(size: 27) {}.eyes : nil, needsUser: false))
                                    .offset(x: HoldGallery.icon.x - 15, y: HoldGallery.icon.y - 12)
                            }
                        }
                }
        }
    }

    private func write(_ name: String) throws {
        let columns = 4, rows = (pictures.count + columns - 1) / columns, size = NSSize(width: 600, height: 600 * Self.size.height / Self.size.width)
        let pictures = pictures
        let sheet = NSImage(size: NSSize(width: size.width * CGFloat(columns), height: size.height * CGFloat(rows)), flipped: true) { _ in
            for (index, (name, picture)) in pictures.enumerated() {
                let place = NSRect(x: CGFloat(index % columns) * size.width, y: CGFloat(index / columns) * size.height, width: size.width, height: size.height)
                NSImage(cgImage: picture, size: size).draw(in: place.insetBy(dx: 1, dy: 1))
                name.draw(at: NSPoint(x: place.minX + 6, y: place.maxY - 20), withAttributes: [
                    .font: NSFont.boldSystemFont(ofSize: 13), .foregroundColor: NSColor.white, .backgroundColor: NSColor.black,
                ])
            }
            return true
        }
        let bitmap = NSBitmapImageRep(cgImage: try XCTUnwrap(sheet.cgImage(forProposedRect: nil, context: nil, hints: nil)))
        let folder = URL(fileURLWithPath: ProcessInfo.processInfo.environment["HC_LOOK"]!)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try XCTUnwrap(bitmap.representation(using: .jpeg, properties: [.compressionFactor: 0.8])).write(to: folder.appendingPathComponent("\(name).jpg"))
    }
}
