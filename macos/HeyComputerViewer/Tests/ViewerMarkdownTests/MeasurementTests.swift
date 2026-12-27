import AppKit
@testable import ViewerMarkdown
@preconcurrency import WebKit
import XCTest

/// Measurements in a window that nobody sees, some of them with limits. They
/// need a quiet machine and a minute:
///
/// ```sh
/// HC_MEASURE=1 swift test --package-path macos/HeyComputerViewer --filter MeasurementTests
/// ```
@MainActor
final class MeasurementTests: XCTestCase {
    /// Ticks of a 120 Hz screen.
    private let hertz = 120.0

    override func setUp() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["HC_MEASURE"] != nil, "set HC_MEASURE=1")
    }

    private func say(_ text: String) {
        print("measured: \(text)")
    }

    /// A question of one line and its answer of one line.
    private func oneLiners(_ count: Int) -> [Stage.Item] {
        (0..<count).flatMap { index -> [Stage.Item] in
            [.native(52), .part(MarkdownPart(html: "<p>Answer \(index), in one line.</p>"), height: 30)]
        }
    }

    private func ordinary(_ count: Int) -> [Stage.Item] {
        (0..<count).flatMap { _ -> [Stage.Item] in
            [.native(52)] + Golden.parts.map { .part($0, height: 2_800) }
        }
    }

    private struct Fling {
        var blanks = Blanks()
        var work: [Double] = []
        var gaps: [Double] = []
        var moved: CGFloat = 0
    }

    /// Turns the wheel over the pages, one event per tick.
    private func fling(_ stage: Stage, velocity: Double, seconds: Double) async -> Fling {
        var result = Fling()
        let observer = CommitObserver { result.blanks.sample(stage.coverage) }
        let from = stage.visible.minY
        let step = (velocity / hertz).rounded()
        let count = Int(seconds * hertz)
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            var index = 0
            var last: Double?
            let timer = DispatchSource.makeTimerSource(flags: .strict, queue: .main)
            timer.schedule(deadline: .now(), repeating: 1 / hertz, leeway: .nanoseconds(0))
            timer.setEventHandler {
                MainActor.assumeIsolated {
                    let start = milliseconds()
                    if let last { result.gaps.append(start - last) }
                    last = start
                    Wheel.turn(stage.window, at: NSPoint(x: 380, y: stage.visible.height / 2), down: step)
                    stage.window.contentView?.layoutSubtreeIfNeeded()
                    CATransaction.flush()
                    result.work.append(milliseconds() - start)
                    index += 1
                    if index == count {
                        timer.cancel()
                        done.resume()
                    }
                }
            }
            timer.resume()
        }
        // Until the last ones have painted.
        await stage.settle()
        result.blanks.sample(stage.coverage)
        observer.stop()
        result.moved = stage.visible.minY - from
        return result
    }

    private func list(_ values: [Double]) -> String {
        values.map { String(format: "%.0f", $0) }.joined(separator: ", ")
    }

    private func flings(
        _ name: String, _ stage: Stage, velocity: Double, seconds: Double, from start: CGFloat = 0
    ) async -> [Fling] {
        var runs: [Fling] = []
        for _ in 0..<3 {
            stage.scroll(to: start)
            await stage.settle()
            runs.append(await fling(stage, velocity: velocity, seconds: seconds))
        }
        let work = runs.map { percentile($0.work, 0.95) }
        let gaps = runs.flatMap(\.gaps)
        say("\(name), \(Int(velocity)) pt/s: longest blank \(list(runs.map(\.blanks.longest))) ms, "
            + "blank in all \(list(runs.map(\.blanks.total))) ms, up to \(runs.map(\.blanks.mostSeen).max()!) parts visible, "
            + "\(stage.pool.pages.count) pages, moved \(Int(runs[0].moved)) pt; "
            + String(format: "work p95 %.1f-%.1f ms, ", work.min()!, work.max()!)
            + String(format: "ticks p95 %.1f ms, max %.1f ms", percentile(gaps, 0.95), gaps.max()!))
        return runs
    }

    /// What flashed on screen with a fixed pool of 8.
    func testFlingsOverOneLineAnswers() async {
        for height in [900.0, 1_440] {
            let stage = Stage(height: height)
            stage.show(oneLiners(200))
            await stage.settle()
            for velocity in [3_000.0, 10_000, 20_000] {
                let runs = await flings("one line, window \(Int(height))", stage, velocity: velocity, seconds: min(1, 14_000 / velocity))
                XCTAssertGreaterThan(runs[0].moved, 2_900)
                XCTAssertLessThan(percentile(runs.flatMap(\.work), 0.95), 8)
                if velocity == 3_000 { XCTAssertEqual(runs.map(\.blanks.longest).max()!, 0) }
                if height == 1_440 { XCTAssertGreaterThanOrEqual(runs.map(\.blanks.mostSeen).max()!, 9) }
            }
            say("one line, window \(Int(height)): \(Memory.report())")
            stage.close()
        }
    }

    func testFlingsOverOrdinaryAnswersAndTheirMemory() async {
        for height in [900.0, 1_440] {
            let stage = Stage(height: height)
            stage.show(ordinary(12))
            await stage.settle()
            try? await Task.sleep(for: .seconds(1))
            say("ordinary, window \(Int(height)), at rest: \(stage.pool.pages.count) pages, \(Memory.report())")
            for velocity in [3_000.0, 10_000, 20_000] {
                _ = await flings("ordinary, window \(Int(height))", stage, velocity: velocity, seconds: 1)
            }
            say("ordinary, window \(Int(height)), after the flings: \(stage.pool.pages.count) pages, \(Memory.report())")
            // Through all of it, there and back, so that pages wear out.
            stage.scroll(to: 0)
            let before = stage.pool.created
            for velocity in [10_000.0, -10_000] {
                let run = await fling(stage, velocity: velocity, seconds: 8)
                say("ordinary, window \(Int(height)), long scroll of \(Int(run.moved)) pt: longest blank \(Int(run.blanks.longest)) ms, "
                    + "in all \(Int(run.blanks.total)) ms, \(stage.pool.created - before) pages replaced or added, \(Memory.report())")
            }
            try? await Task.sleep(for: .seconds(5))
            say("ordinary, window \(Int(height)), 5 s after the long scroll: \(stage.pool.pages.count) pages, \(Memory.report())")
            stage.pool.isInUse = false
            stage.pool.trim(now: .now + .seconds(31))
            for wait in [1, 4] {
                try? await Task.sleep(for: .seconds(wait))
                say("ordinary, window \(Int(height)), \(wait) s after shrinking: \(stage.pool.pages.count) pages, \(Memory.report())")
            }
            stage.close()
        }
    }

    /// What a page keeps of what it has shown.
    func testGrowthByReuse() async {
        let stage = Stage()
        let host = MarkdownPartView(frame: NSRect(x: 0, y: 0, width: Stage.width, height: 3_000))
        stage.document.addSubview(host)
        stage.document.setFrameSize(host.frame.size)
        stage.show([.part(Golden.parts[1], height: 3_000)])
        await stage.settle()
        let page = stage.views[0].page(at: 0)!
        let pid = SPI.processID(of: page)
        var sizes: [String] = []
        for reuse in 0...300 {
            host.show(Golden.parts[reuse % 3], state: PartState())
            host.mount(page, stretch: 0, generation: 10_000 + reuse)
            await stage.until("painted") { host.isPainted(in: host.bounds) }
            if reuse % 50 == 0 || [5, 10, 20, 30, 40].contains(reuse) { sizes.append("\(reuse): \(Int(Memory.megabytes(of: pid)))") }
            _ = host.unmount(0)
        }
        say("one page, 3,000 pt each time, MB after reuses: \(sizes.joined(separator: ", "))")
        try? await Task.sleep(for: .seconds(8))
        say("the same page 8 s later: \(Int(Memory.megabytes(of: pid))) MB")
        stage.close()
    }

    /// A code block 40 windows long.
    func testAHugeBlock() async {
        let lines = 36_000 / 22
        let block = MarkdownPart(html: "<div class=\"code-block\" data-code-index=\"0\" data-lang=\"text\" data-runnable=\"false\" data-raw=\"\"><div class=\"code-body\"><pre class=\"shiki-flexoki\"><code>"
            + (0..<lines).map { "<span class=\"line\"><span class=\"tk-kw\">let</span> <span class=\"tk-fg\">value\($0)</span> = <span class=\"tk-num\">\($0)</span>;</span>" }.joined()
            + "</code></pre></div></div>")
        let stage = Stage()
        let before = Memory.webKit().total
        stage.show([.part(block, height: 36_000)])
        await stage.settle()
        try? await Task.sleep(for: .seconds(1))
        say("36,000 pt of code in stretches: \(stage.pool.pages.count) pages, \(Int(Memory.webKit().total - before)) MB")
        for velocity in [3_000.0, 10_000] {
            _ = await flings("36,000 pt of code", stage, velocity: velocity, seconds: 1, from: 8_000)
        }
        for wait in [0, 8] {
            try? await Task.sleep(for: .seconds(wait))
            say("36,000 pt of code \(wait) s after the flings: \(stage.pool.pages.count) pages, "
                + "\(Int(Memory.webKit().total - before)) MB, the largest page process \(Int(Memory.webKit().largest)) MB")
        }

        // As it would be with one page for all of it.
        let page = stage.views[0].page(at: stage.views[0].mountedStretches[0])!
        let old = Memory.megabytes(of: SPI.processID(of: page))
        page.frame.size.height = 36_000
        try? await Task.sleep(for: .seconds(2))
        say("36,000 pt of code in one page: \(Int(Memory.megabytes(of: SPI.processID(of: page)) - old)) MB more than a stretch")
        stage.close()
    }
}
