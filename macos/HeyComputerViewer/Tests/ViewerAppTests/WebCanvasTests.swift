import AppKit
@testable import HeyComputerViewer
@testable import ViewerShared
@preconcurrency import SwiftUI
@preconcurrency import WebKit
import XCTest

/// The way of a morning with the native view switched off: a daemon, the real bridge,
/// the app's state and the web canvas, in a window that nobody sees.
///
/// `HC_CANVAS_PICTURE` names a file for a picture of the brief, `HC_OLD_DAEMON` the
/// binary of an older server.
@MainActor
final class WebCanvasTests: XCTestCase {
    private final class FarWindow: NSWindow {
        override var screen: NSScreen? { NSScreen.screens.first }
        override var occlusionState: NSWindow.OcclusionState { .visible }
        override var canBecomeKey: Bool { false }
        override var canBecomeMain: Bool { false }
        override func constrainFrameRect(_ frame: NSRect, to screen: NSScreen?) -> NSRect { frame }
    }

    private let old = ProcessInfo.processInfo.environment["HC_OLD_DAEMON"]
    private var daemon: ScratchDaemon!
    private var window: FarWindow?
    private var router: CanvasBridgeRouter?
    private var state: AppState!
    private var web: WKWebView!

    override func tearDown() async throws {
        NativeConversation.forget()
        await quit()
        if let daemon {
            await daemon.stop()
            if testRun?.totalFailureCount == 0 { daemon.remove() } else { print("kept: \(daemon.folder.path)") }
        }
    }

    private func start(other: String? = nil) async throws {
        daemon = try ScratchDaemon(script: NativeConversationTests.script(), other: other)
        try await daemon.start()
        NativeConversation.choose(false)
        XCTAssertFalse(NativeConversation.isOn)
    }

    private func quit() async {
        window?.contentView = nil
        window?.close()
        (window, router, web) = (nil, nil, nil)
        await state?.bridge.stop()
        state = nil
    }

    private func launch() async throws {
        await quit()
        NSApplication.shared.setActivationPolicy(.prohibited)
        state = AppState(bridge: BridgeClient(
            configPath: daemon.config, socketPath: daemon.socket, stateDir: daemon.state.path, binaryOverride: daemon.binary
        ))
        // As the window does it.
        let router = CanvasBridgeRouter()
        self.router = router
        state.onCanvasEvent = { [weak state] type, payload in
            guard let state else { return }
            router.routeAppStateEvent(type: type, payload: payload, selectedTab: state.selectedTab)
        }
        let size = NSSize(width: 900, height: 1_700)
        let screens = NSScreen.screens.reduce(NSRect.zero) { $0.union($1.frame) }
        let window = FarWindow(
            contentRect: NSRect(origin: NSPoint(x: screens.minX - 40_000, y: screens.minY - 40_000), size: size),
            styleMask: [.borderless], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.ignoresMouseEvents = true
        window.sharingType = .none
        window.collectionBehavior = [.transient, .ignoresCycle, .fullScreenNone]
        window.appearance = NSAppearance(named: .aqua)
        let host = NSHostingView(rootView: CanvasWebView(appState: state, router: router, topInset: 52, bottomInset: 146))
        host.frame = NSRect(origin: .zero, size: size)
        window.contentView = host
        self.window = window
        window.orderBack(nil)
        XCTAssertFalse(NSScreen.screens.contains { $0.frame.intersects(window.frame) })
        await state.boot()
        XCTAssertTrue(state.isBooted)
        XCTAssertNil(state.conversation)
        // The window says it, and this one is light.
        state.themeManager.syncSystemColorScheme(.light)
        func find(_ view: NSView) -> WKWebView? { view as? WKWebView ?? view.subviews.lazy.compactMap(find).first }
        try await until("the canvas is there") {
            host.layoutSubtreeIfNeeded()
            self.web = find(host)
            return self.web != nil && self.state.isCanvasReady
        }
        let selector = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
        if web.responds(to: selector), let method = web.method(for: selector) {
            unsafeBitCast(method, to: (@convention(c) (AnyObject, Selector, Bool) -> Void).self)(web, selector, false)
        }
        _ = await js("window.hcProblems = []; addEventListener('error', e => hcProblems.push(e.message)); addEventListener('unhandledrejection', e => hcProblems.push(String(e.reason))); ''")
    }

    private func js(_ script: String) async -> String {
        (try? await web.evaluateJavaScript(script, in: nil, contentWorld: .page)).flatMap { $0 as? String } ?? ""
    }

    private func text() async -> String { await js("document.body.innerText") }

    private func until(_ what: String, timeout: TimeInterval = 20, line: UInt = #line, _ isTrue: () async -> Bool) async throws {
        let end = Date(timeIntervalSinceNow: timeout)
        while Date.now < end {
            if await isTrue() { return }
            try? await Task.sleep(for: .milliseconds(15))
        }
        let page = web == nil ? "" : await text()
        XCTFail("not in \(timeout) s: \(what)\n\(state.isStreaming) \(state.activeStreamId ?? "-") \(state.toasts.map(\.message))\n\(page.suffix(1_500))", line: line)
        throw CancellationError()
    }

    private func untilShown(_ words: String, line: UInt = #line) async throws {
        try await until("“\(words)” is shown", line: line) { await self.text().contains(words) }
    }

    private func untilIdle(line: UInt = #line) async throws {
        try await until("the answer is over", line: line) { !self.state.isStreaming && self.state.activeStreamId == nil }
    }

    private func ask(_ text: String) async {
        state.composerText = text
        await state.sendPrompt()
    }

    private func count(_ words: String) async -> Int { await text().components(separatedBy: words).count - 1 }

    private func killBridge() throws {
        let bridges = daemon.children(of: ProcessInfo.processInfo.processIdentifier).filter { pid in
            let ps = Process()
            ps.executableURL = URL(fileURLWithPath: "/bin/ps")
            ps.arguments = ["-o", "command=", "-p", "\(pid)"]
            let output = Pipe()
            ps.standardOutput = output
            guard (try? ps.run()) != nil else { return false }
            let command = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            ps.waitUntilExit()
            return command.contains(daemon.config) && command.contains("viewer-bridge")
        }
        XCTAssertEqual(bridges.count, 1)
        for pid in bridges { Darwin.kill(pid, SIGKILL) }
    }

    func testAMorningInTheCanvas() async throws {
        try await start()
        try await launch()
        await ask("my morning brief")
        try await untilIdle()

        // 1. It is stored, and opened by another start.
        try await launch()
        await state.selectTurn(1)
        try await untilShown("Confirm & Activate Plan")
        try await untilShown("Have a good one.")
        let cards = await js("[...document.querySelectorAll('[class*=\"hc-widget-\"], .hc-card')].map(e => e.className).join('\\n')")
        print("cards:\n\(cards)")
        XCTAssertTrue(cards.contains("hc-widget-day_plan"))
        XCTAssertTrue(cards.contains("hc-widget-album_of_the_day"))
        XCTAssertFalse(cards.split(separator: "\n").contains { $0.split(separator: " ").contains("hc-card") })
        if let path = ProcessInfo.processInfo.environment["HC_CANVAS_PICTURE"] {
            try await Task.sleep(for: .milliseconds(1_200))
            let image = try await web.takeSnapshot(configuration: nil)
            let bitmap = try XCTUnwrap(image.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:)))
            let paper = NSImage(size: image.size)
            paper.addRepresentation(bitmap)
            let result = NSImage(size: image.size, flipped: false) { area in
                NSColor(red: 1, green: 252 / 255, blue: 240 / 255, alpha: 1).setFill()
                area.fill()
                paper.draw(in: area)
                return true
            }
            let png = result.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:))?.representation(using: .png, properties: [:])
            try XCTUnwrap(png).write(to: URL(fileURLWithPath: path))
        }

        // 2. The plan.
        _ = await js("[...document.querySelectorAll('button')].find(b => b.textContent === 'Confirm & Activate Plan').click(); ''")
        try await untilShown("Writing the calendar.")
        XCTAssertTrue(state.isStreaming)
        let early = await text()
        XCTAssertFalse(early.contains("The plan is active."))
        XCTAssertFalse(early.contains("Confirm and activate my Day Plan"))
        // Which the agent writes when it has done all of it.
        let plans = daemon.state.appendingPathComponent("proactive")
        try FileManager.default.createDirectory(at: plans, withIntermediateDirectories: true)
        try "{}".write(to: plans.appendingPathComponent("day-plan-2026-03-14.json"), atomically: true, encoding: .utf8)
        try await untilShown("The plan is active.")
        try await untilIdle()
        try await untilShown("Plan Activated ✓")

        // 3. A question.
        await ask("tell me of the ferry")
        try await untilShown("Part 2")
        XCTAssertTrue(state.isStreaming)
        let middle = await text()
        XCTAssertFalse(middle.contains("Part 12"))
        try await untilShown("Part 12")
        try await untilIdle()

        // 4. One that waits. The daemon answers it after this one.
        await ask("take your time")
        try await untilShown("First.")
        state.composerText = "and then"
        await state.queuePrompt()
        try await untilShown("and then")
        try await untilShown("Second.")
        try await untilIdle()
        try? await Task.sleep(for: .milliseconds(1_500))
        let isFollowed = await text().contains("The follow-up is answered.")
        print("the queued follow-up is on the page by itself: \(isFollowed)")
        await state.selectTurn(try XCTUnwrap(state.lastTurnId))
        try await untilShown("The follow-up is answered.")

        // 5. Stop.
        await ask("never end")
        try await untilShown("It goes on.")
        await state.cancelActiveStream()
        try await untilIdle()

        // 6. Another thread during an answer, a message there, and back.
        let first = try XCTUnwrap(state.lastTurnId)
        state.startNewThread()
        await ask("something else")
        try await untilIdle()
        let second = try XCTUnwrap(state.lastTurnId)
        await state.selectTurn(first)
        await ask("take your time")
        try await until("it streams") { self.state.streamingTurnId != nil }
        let left = try XCTUnwrap(state.streamingTurnId)
        await state.selectTurn(second)
        XCTAssertFalse(state.isStreaming)
        await ask("and here")
        try await untilIdle()
        let here = try await state.bridge.send(command: "load_thread", fields: ["turn_id": .uint(try XCTUnwrap(state.lastTurnId))], as: ViewerThread.self)
        XCTAssertEqual(here.primaryConversationId, second)
        let page = await text()
        XCTAssertFalse(page.contains("First."))
        await state.selectTurn(left)
        try await until("the one that was left is over") { !self.state.isStreaming }
        await state.selectTurn(left)
        try await untilShown("Second.")

        // 7. The bridge dies in the middle, then a new thread.
        for _ in 0..<2 {
            await ask("never end")
            try await untilShown("It goes on.")
            let running = try XCTUnwrap(state.streamingTurnId)
            try killBridge()
            try await Task.sleep(for: .milliseconds(900))
            state.startNewThread()
            for text in ["my morning brief", "tell me of the ferry"] {
                await ask(text)
                try await untilIdle()
            }
            try await untilShown("Part 12")
            await state.cancelActiveStream(conversationId: running)
        }

        // 8. The daemon starts again in the middle.
        await ask("never end")
        try await untilShown("It goes on.")
        await daemon.stop()
        try await Task.sleep(for: .milliseconds(700))
        try await daemon.start()
        try await untilIdle()
        await ask("tell me of the ferry")
        try await untilIdle()
        let parts = await count("Part 12")
        XCTAssertEqual(parts, 2)

        let problems = await js("hcProblems.join('\\n')")
        XCTAssertEqual(problems, "")
    }

    func testAnOlderServer() async throws {
        guard let old else { throw XCTSkip("HC_OLD_DAEMON is not set") }
        try await start(other: old)
        try await launch()
        await ask("my morning brief")
        try await untilIdle()
        try await launch()
        await state.selectTurn(1)
        try await untilShown("Confirm & Activate Plan")
        try await untilShown("Have a good one.")
        await ask("tell me of the ferry")
        try await untilShown("Part 2")
        try await untilShown("Part 12")
        try await untilIdle()
        let problems = await js("hcProblems.join('\\n')")
        XCTAssertEqual(problems, "")
    }
}
