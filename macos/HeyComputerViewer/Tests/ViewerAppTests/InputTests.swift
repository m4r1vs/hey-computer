import AppKit
@testable import HeyComputerViewer
import SwiftUI
@testable import ViewerConversation
@testable import ViewerLook
@testable import ViewerShared
import XCTest

/// The mouse and the keyboard, sent through the app to the real views in a window that nobody sees: whatever runs
/// for them runs here too. Swift ends a program for some mistakes that no compiler finds.
@MainActor
final class InputTests: XCTestCase {
    private var window: NSWindow!
    private var state: AppState!
    private static let size = NSSize(width: 1_120, height: 700)

    override func setUp() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        object_setClass(NSApplication.shared, WindowGallery.FrontApp.self)
    }

    override func tearDown() async throws {
        window?.contentView = nil
        window?.close()
        await state?.bridge.stop()
        WindowGallery.window = nil
        object_setClass(NSApplication.shared, NSApplication.self)
    }

    private func show(_ scene: WindowGallery.Scene) async throws {
        state = try await WindowGallery.state(URL(fileURLWithPath: "/nowhere"), scene, in: FileManager.default.temporaryDirectory)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let window = WindowGallery.FarWindow(
            contentRect: NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: Self.size),
            styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.acceptsMouseMovedEvents = true
        window.contentView = host()
        window.orderBack(nil)
        (self.window, WindowGallery.window) = (window, window)
        try await Task.sleep(for: .milliseconds(600))
    }

    private func host() -> NSView {
        let host = NSHostingView(rootView: WindowView(appState: state))
        host.sizingOptions = []
        return host
    }

    private func find<V: NSView>(_ kind: V.Type) -> V? {
        func look(_ view: NSView) -> V? { view as? V ?? view.subviews.lazy.compactMap(look).first }
        return window.contentView.flatMap(look)
    }

    private func mouse(_ type: NSEvent.EventType, _ place: CGPoint) throws {
        NSApp.sendEvent(try XCTUnwrap(.mouseEvent(
            with: type, location: place, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
            context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseDown ? 1 : 0
        )))
        guard type == .mouseMoved, let view = window.contentView else { return }
        // Nobody sees the window, so the system does not ask who wants to know of the pointer.
        for case let owner as SeatView in view.trackingAreas.map(\.owner) {
            owner.mouseMoved(with: try XCTUnwrap(.mouseEvent(
                with: type, location: place, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                eventNumber: 0, clickCount: 0, pressure: 0
            )))
        }
    }

    private func key(_ type: NSEvent.EventType, _ key: UInt16, _ text: String, _ flags: NSEvent.ModifierFlags = []) throws -> NSEvent {
        try XCTUnwrap(.keyEvent(
            with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
            context: nil, characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: key
        ))
    }

    private func press(_ code: UInt16, _ text: String, _ flags: NSEvent.ModifierFlags = []) throws {
        for type in [NSEvent.EventType.keyDown, .keyUp] { NSApp.sendEvent(try key(type, code, text, flags)) }
    }

    /// With and without the phases of a hand on a trackpad.
    private func scroll(at place: CGPoint, by distance: Int32) throws {
        let view = try XCTUnwrap(window.contentView?.hitTest(place))
        for phase in [0, 1, 2, 4] as [Int64] {
            let event = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: distance, wheel2: 0, wheel3: 0))
            event.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase)
            view.scrollWheel(with: try XCTUnwrap(NSEvent(cgEvent: event)))
        }
    }

    private func middle(of seat: SeatView) -> CGPoint {
        seat.convert(CGPoint(x: seat.stage.bar.place.x, y: seat.stage.bar.size.height - seat.stage.bar.place.y), to: nil)
    }

    func testTheMouseInTheWindow() async throws {
        for scene in [WindowGallery.Scene.thread, .question, .working, .list, .switcher] {
            try await show(scene)
            let stage = find(SeatView.self)?.stage
            for y in stride(from: 5.0, to: Self.size.height, by: 45) {
                for x in stride(from: 5.0, to: Self.size.width, by: 90) {
                    try mouse(.mouseMoved, CGPoint(x: x, y: y))
                    stage?.advance(0.01)
                }
            }
            for y in [100.0, 350, 600] { try scroll(at: CGPoint(x: 560, y: y), by: -30) }
            for size in [NSSize(width: 760, height: 520), NSSize(width: 1_600, height: 1_000), Self.size] {
                window.setContentSize(size)
                window.layoutIfNeeded()
                stage?.advance(0.1)
            }
            // It goes, and comes back, with the face in the middle of something.
            stage?.show(.thinking)
            stage?.advance(0.2)
            window.orderOut(nil)
            window.contentView = nil
            stage?.advance(0.2)
            window.contentView = host()
            window.orderBack(nil)
            try await Task.sleep(for: .milliseconds(100))
            XCTAssertEqual(find(SeatView.self) == nil, stage == nil, scene.rawValue)
            try await tearDown()
            try await setUp()
        }
    }

    func testTheFaceIsPokedAndDragged() async throws {
        try await show(.thread)
        let seat = try XCTUnwrap(find(SeatView.self)), stage = seat.stage
        stage.advance(3)
        XCTAssertEqual(stage.bar.place.nearness, 1)
        for end in [CGVector.zero, CGVector(dx: 60, dy: 40)] {
            let face = middle(of: seat)
            XCTAssertTrue(window.contentView?.hitTest(face) === seat, "nothing lies over it")
            try mouse(.mouseMoved, face)
            try mouse(.leftMouseDown, face)
            XCTAssertEqual(stage.bar.face.shownMood, .braced)
            try mouse(.leftMouseDragged, CGPoint(x: face.x + end.dx, y: face.y + end.dy))
            stage.advance(0.1)
            try mouse(.leftMouseUp, CGPoint(x: face.x + end.dx, y: face.y + end.dy))
            // Let go beside it is no poke.
            XCTAssertEqual(stage.bar.face.shownMood, end == .zero ? .surprised : .calm)
            stage.advance(4)
        }
    }

    func testWritingInTheComposer() async throws {
        try await show(.thread)
        let field = try XCTUnwrap(find(ComposerNSTextView.self)), stage = try XCTUnwrap(find(SeatView.self)).stage
        window.makeFirstResponder(field)
        // macOS brings the keys to a field, and makes letters of them, only in the app in front.
        func type(_ text: String) { for letter in text { field.insertText(String(letter), replacementRange: NSRange(location: NSNotFound, length: 0)) } }
        type(String(repeating: "Hello world ", count: 12))
        XCTAssertEqual(field.string, String(repeating: "Hello world ", count: 12))
        field.keyDown(with: try key(.keyDown, 36, "\r", .shift))
        type("how")
        field.keyDown(with: try key(.keyDown, 13, "w", .control))
        stage.advance(0.1)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(state.composerText, String(repeating: "Hello world ", count: 12) + "\n")
        XCTAssertEqual(stage.bar.state, .typing)
        XCTAssertNotNil(stage.bar.caret, "the face looks at it")
        field.selectAll(nil)
        field.deleteBackward(nil)
        XCTAssertEqual(field.string, "")
        field.keyDown(with: try key(.keyDown, 53, "\u{1b}"))
        XCTAssertFalse(window.firstResponder === field)
        for (key, letter) in [(38, "j"), (40, "k"), (5, "g"), (5, "g"), (49, " "), (125, "\u{F701}"), (121, "\u{F72D}"), (116, "\u{F72C}")] as [(UInt16, String)] {
            try press(key, letter)
        }
        try press(40, "k", .command)
        XCTAssertTrue(state.switcherVisible)
        try await Task.sleep(for: .milliseconds(100))
        try press(125, "\u{F701}")
        try press(53, "\u{1b}")
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertFalse(state.switcherVisible)
        try press(3, "f", .command)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertTrue(state.findVisible)
        try press(53, "\u{1b}")
        XCTAssertFalse(state.findVisible)
    }

    /// Of the prompt, out of sight. Its time is that of the test.
    private func showPrompt(_ scene: PromptScene, onKey: @escaping (NSEvent) -> Bool = { _ in false }) async throws -> PromptPanel {
        state = try await WindowGallery.state(URL(fileURLWithPath: "/nowhere"), .list, in: FileManager.default.temporaryDirectory, isPrompt: true)
        let panel = PromptPanel(title: "", onKey: onKey)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let frame = NSRect(x: screens.minX - 40_000, y: screens.minY - 40_000, width: 1_440, height: 860)
        panel.setFrame(frame, display: false)
        let host = NSHostingView(rootView: PromptView(appState: state, scene: scene))
        host.sizingOptions = []
        panel.contentView = host
        window = panel
        (scene.roof, scene.icon) = (30, CGPoint(x: 1_200, y: 15))
        panel.orderBack(nil)
        XCTAssertEqual(panel.frame, frame, "it stays out of sight")
        try await Task.sleep(for: .milliseconds(300))
        return panel
    }

    /// The face stands in front of the answer, and takes the mouse from nothing but what it covers.
    func testWhatIsBesideTheFaceCanBeClicked() async throws {
        let scene = PromptScene()
        let panel = try await showPrompt(scene)
        await state.selectTurn(3)
        scene.open(isQuick: true)
        scene.stage.advance(3)
        try await Task.sleep(for: .milliseconds(700))
        let view = state.conversation.view, content = try XCTUnwrap(panel.contentView)
        let seat = try XCTUnwrap(find(SeatView.self)), face = middle(of: seat)
        view.scroll(to: .y(260))
        XCTAssertTrue(content.hitTest(face) === seat)
        for x in [60.0, 300, 600] {
            let place = CGPoint(x: face.x + x, y: face.y)
            XCTAssertTrue(seat.convert(seat.bounds, to: nil).contains(place))
            XCTAssertEqual(content.hitTest(place)?.isDescendant(of: view), true, "\(x)")
        }
    }

    /// Wrong: the glass has no room for the field when it is a drop, and a scale of 0 ends the app once the field
    /// is to be drawn again, as it is when its words were just sent.
    func testTheFieldIsEmptiedWhileThePromptLeaves() async throws {
        let scene = PromptScene()
        let panel = try await showPrompt(scene)
        func wait(_ seconds: Double) async throws {
            for _ in 0..<Int(seconds * 30) {
                scene.stage.advance(1 / 30)
                try await Task.sleep(for: .milliseconds(8))
            }
        }
        for round in 0..<3 {
            scene.listen()
            try await wait(1)
            scene.open(isQuick: false)
            try await wait(1)
            let field = try XCTUnwrap(find(ComposerNSTextView.self))
            XCTAssertTrue(panel.makeFirstResponder(field))
            field.insertText("Do I need an umbrella?", replacementRange: NSRange(location: NSNotFound, length: 0))
            _ = scene.close()
            try await wait(0.3 * Double(round + 1))
            state.composerText = ""
            try await wait(1.5)
            XCTAssertEqual(field.string, "")
            XCTAssertLessThan(scene.stage.way.part, 0.01, "it is a drop")
        }
    }

    /// The panel of the prompt, with the way of the drop from any moment to any other one.
    func testThePrompt() async throws {
        let scene = PromptScene(), stage = scene.stage
        var keys: [UInt16] = []
        let panel = try await showPrompt(scene) { keys.append($0.keyCode); return $0.keyCode == 53 }
        func wait(_ seconds: Double) { for _ in 0..<Int(seconds * 60) { stage.advance(1 / 60) } }
        for pause in [0.05, 0.3, 1.2] {
            scene.listen()
            wait(pause)
            stage.hold(CGSize(width: 200, height: 20))
            wait(pause)
            scene.open(isQuick: false)
            wait(pause)
            for place in [CGPoint(x: 400, y: 700), CGPoint(x: 410, y: 690), CGPoint(x: 720, y: 400)] {
                panel.sendEvent(try XCTUnwrap(.mouseEvent(
                    with: .mouseMoved, location: place, modifierFlags: [], timestamp: 0, windowNumber: panel.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 0, pressure: 0
                )))
                find(SeatView.self)?.mouseMoved(with: try XCTUnwrap(NSApp.currentEvent ?? .mouseEvent(
                    with: .mouseMoved, location: place, modifierFlags: [], timestamp: 0, windowNumber: panel.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 0, pressure: 0
                )))
            }
            _ = scene.close()
            wait(pause)
            scene.listen()
            wait(pause)
            _ = scene.close(sulks: true)
            wait(2)
        }
        scene.open(isQuick: true)
        try await Task.sleep(for: .milliseconds(200))
        let field = try XCTUnwrap(find(ComposerNSTextView.self))
        panel.makeFirstResponder(field)
        func send(_ type: NSEvent.EventType, _ code: UInt16, _ text: String, _ flags: NSEvent.ModifierFlags = []) throws {
            panel.sendEvent(try XCTUnwrap(.keyEvent(
                with: type, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: panel.windowNumber, context: nil,
                characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code
            )))
        }
        for (code, text, flags) in [(4, "h", []), (49, " ", []), (4, "h", []), (13, "w", .control), (123, "\u{F702}", .control), (0, "a", .control), (6, "z", .control), (53, "\u{1b}", [])]
            as [(UInt16, String, NSEvent.ModifierFlags)] {
            try send(.keyDown, code, text, flags)
            try send(.keyUp, code, text, flags)
        }
        XCTAssertEqual(keys.last, 53)
        _ = scene.close()
        wait(2)
    }

    /// The system draws the face of the menu bar wherever it likes.
    func testTheMenuBarIsDrawnOnAnyThread() async throws {
        let image = MenuBarItem.picture(SmallFace(size: 27) {}.eyes, needsUser: true)
        let bytes = await Task.detached { image.tiffRepresentation?.count ?? 0 }.value
        XCTAssertGreaterThan(bytes, 0)
    }
}
