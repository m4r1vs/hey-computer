import AppKit
@testable import ViewerMarkdown
import XCTest

/// What needs no page.
final class PageLogicTests: XCTestCase {
    func testOnlyKnownMessagesWithNumbersAreRead() {
        XCTAssertEqual(PageMessage(["type": "ready"]), .ready)
        XCTAssertEqual(
            PageMessage(["type": "code", "generation": 3, "button": "run", "number": 2, "shown": "ls", "lang": "sh"]),
            .code(generation: 3, .run, number: 2, shown: "ls")
        )
        XCTAssertEqual(
            PageMessage(["type": "link", "generation": 3, "use": "send", "href": "#a", "text": "b"]),
            .link(generation: 3, .send, href: "#a", text: "b")
        )
        XCTAssertEqual(PageMessage(["type": "height", "generation": 1, "height": 12.5]), .height(generation: 1, 12.5))
        let refused: [Any] = [
            "ready", ["type": 1], ["type": "send_prompt", "generation": 1, "prompt": "x"],
            ["type": "code", "generation": 1, "button": "run_now", "number": 0, "shown": ""],
            ["type": "code", "generation": 1, "button": "run", "number": -1, "shown": ""],
            ["type": "code", "generation": 1, "button": "run", "number": 0.5, "shown": ""],
            ["type": "code", "button": "run", "number": 0, "shown": ""],
            ["type": "code", "generation": 1, "button": "run", "number": 0],
            ["type": "height", "generation": 1, "height": Double.infinity],
            ["type": "height", "generation": 1, "height": 1e12],
            ["type": "link", "generation": 1, "use": "open", "href": "#a", "text": ""],
            ["type": "link", "generation": 1, "use": "follow", "href": 0, "text": ""],
        ]
        for body in refused { XCTAssertNil(PageMessage(body), "\(body)") }
    }

    func testCodeAndLinksAreReadFromTheHTML() {
        let parts = Golden.parts
        let shell = MarkdownSource.codeBlock(0, in: parts[0].html)
        XCTAssertEqual(shell?.lang, "sh")
        // The text of this part also says `data-code-index="0" … data-raw="forged"`.
        XCTAssertEqual(
            shell?.source,
            "# Print the tide table for the week.\nfor day in mon tue wed; do\n  echo \"$day <high & low>\"\ndone"
        )
        XCTAssertTrue(MarkdownSource.isRunnable(0, in: parts[0].html))
        XCTAssertNil(MarkdownSource.codeBlock(1, in: parts[0].html))
        XCTAssertEqual(MarkdownSource.codeBlock(1, in: parts[1].html)?.lang, "python")
        XCTAssertFalse(MarkdownSource.isRunnable(2, in: parts[3].html))

        XCTAssertEqual(MarkdownSource.links(in: parts[0].html).map(\.href), ["#log"])
        let articles = MarkdownSource.links(in: parts[2].html)
        XCTAssertEqual(articles.first?.href, "https://example.org/river?page=1&part=2")
        XCTAssertEqual(articles.first?.text, "The river that moved")
        XCTAssertEqual(articles.dropFirst().first?.text, "Ropes")
        XCTAssertNil(MarkdownSource.link(to: "https://example.org/", text: "Ropes", in: parts[2].html))
        XCTAssertFalse(MarkdownSource.defines(footnote: "log", in: parts[0].html))
        XCTAssertTrue(MarkdownSource.defines(footnote: "log", in: parts[3].html))
    }

    /// Swift sees one character in a mark and what it joins, wherever tags begin
    /// and end.
    func testMarksThatJoinHideNoTag() {
        for mark in ["\u{FE0F}", "\u{0301}", "\u{0600}", "\u{200D}", "\u{110BD}", "\r"] {
            let html = "\(mark)<details class=\"md-details\"><summary>a</summary></details>\(mark)"
                + "<a href=\"#a&quot;\(mark)\">\(mark)b&amp;\(mark)</a>\(mark)"
                + "<div class=\"footnote-definition\" id=\"a&quot;\(mark)\">"
            XCTAssertEqual(MarkdownSource.detailsCount(html), 1)
            let link = MarkdownSource.link(to: "#a\"\(mark)", text: "", in: html)
            XCTAssertEqual(link.map { Array($0.href.utf8) }, Array("#a\"\(mark)".utf8))
            XCTAssertTrue(MarkdownSource.defines(footnote: "a\"\(mark)", in: html))
        }
        XCTAssertFalse(MarkdownSource.isShown("caf\u{E9}", as: "cafe\u{301}"))
        XCTAssertTrue(MarkdownSource.isShown("a\r\nb", as: "a\nb"))
        // Line ends at the very end do not count, and nothing else there.
        XCTAssertTrue(MarkdownSource.isShown("a\r\n\n", as: "a"))
        XCTAssertTrue(MarkdownSource.isShown("a", as: "a\n"))
        XCTAssertTrue(MarkdownSource.isShown("\n\n", as: ""))
        for (source, shown) in [("a ", "a"), ("a\n ", "a"), ("a\n \n", "a"), ("a\r", "a"), ("\na", "a"), ("a\n\nb", "a\nb"), ("a\u{2028}", "a"), (" ", "")] {
            XCTAssertFalse(MarkdownSource.isShown(source, as: shown), "\(source.debugDescription) as \(shown.debugDescription)")
        }
    }

    func testDetailsCountThroughTheAnswer() {
        XCTAssertEqual(Golden.parts.map(\.detailsBefore), [0, 1, 1, 2])
    }

    func testAVeryLongPartHasStretches() {
        func ends(_ height: CGFloat) -> [CGFloat] {
            MarkdownPartView.stretches(height: height).map(\.upperBound)
        }
        XCTAssertEqual(ends(0), [0])
        XCTAssertEqual(ends(4_500), [4_500])
        XCTAssertEqual(ends(4_501), [3_000, 4_501])
        XCTAssertEqual(ends(10_000), [3_000, 6_000, 10_000])
        XCTAssertEqual(ends(36_000).count, 12)
    }

    func testVisiblePartsComeFirst() {
        let slots = (0..<100).map { CGFloat($0) * 135..<CGFloat($0) * 135 + 60 }
        let limit = PagePlan.limit(viewport: 1_440)
        XCTAssertEqual(limit, 14)
        XCTAssertEqual(PagePlan.limit(viewport: 900), 10)
        let wanted = PagePlan.wanted(slots, visible: 5_400..<6_840, goingDown: true, limit: limit)
        XCTAssertEqual(wanted.count, 14)
        XCTAssertEqual(Set(wanted.prefix(11)), Set(40...50))
        XCTAssertEqual(wanted.suffix(3), [51, 52, 39])
        let up = PagePlan.wanted(slots, visible: 5_400..<6_840, goingDown: false, limit: limit)
        XCTAssertEqual(up.suffix(3), [39, 38, 51])
        // Ordinary answers need few.
        let long = (0..<20).map { CGFloat($0) * 3_000..<CGFloat($0) * 3_000 + 2_900 }
        XCTAssertEqual(PagePlan.wanted(long, visible: 6_500..<7_400, goingDown: true, limit: 10), [2, 1])
        XCTAssertEqual(PagePlan.wanted(long, visible: 8_000..<8_900, goingDown: true, limit: 10), [2, 3])
        // What is visible always has a page.
        let dense = (0..<100).map { CGFloat($0) * 50..<CGFloat($0) * 50 + 40 }
        XCTAssertEqual(PagePlan.wanted(dense, visible: 1_000..<1_900, goingDown: true, limit: 10).sorted(), Array(20..<38))
        XCTAssertEqual(PagePlan.wanted([], visible: 0..<900, goingDown: true, limit: 10), [])
    }

    func testAGestureHasOneReceiver() {
        typealias Step = (phase: NSEvent.Phase, momentum: NSEvent.Phase, dx: CGFloat, dy: CGFloat)
        func run(_ steps: [Step]) -> [String] {
            var latch = WheelLatch<Int>()
            return steps.enumerated().map { index, step in
                latch.route(index, phase: step.phase, momentum: step.momentum, dx: step.dx, dy: step.dy)
                    .map { "\($0.0)\($0.1 == .page ? "p" : "c")" }.joined(separator: " ")
            }
        }
        // Sideways at first, then drifting down.
        XCTAssertEqual(
            run([(.began, [], 3, 1), (.changed, [], 1, 9), (.ended, [], 0, 0), ([], .began, 0, 5), ([], .ended, 0, 0)]),
            ["0p", "1p", "2p", "3p", "4p"]
        )
        // Resting fingers say nothing yet: the first movement decides, for them too.
        XCTAssertEqual(
            run([(.mayBegin, [], 0, 0), (.began, [], 0, 0), (.changed, [], 4, 1), (.mayBegin, [], 0, 0), (.began, [], 0, 2)]),
            ["", "", "0p 1p 2p", "", "3c 4c"]
        )
        XCTAssertEqual(run([(.mayBegin, [], 0, 0), (.cancelled, [], 0, 0), (.began, [], 1, 5)]), ["", "", "2c"])
        // A mouse wheel has no gestures.
        XCTAssertEqual(run([([], [], 0, 3), ([], [], 3, 0)]), ["0c", "1p"])
    }
}
