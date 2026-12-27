import AppKit
@testable import ViewerMarkdown
@preconcurrency import WebKit
import XCTest

/// With real pages, in a window that nobody sees.
@MainActor
final class PageTests: XCTestCase {
    private var stage: Stage!
    /// The images that pages asked the app for.
    private var imagesAsked: [String] = []

    override func setUp() async throws {
        stage = Stage(image: { [unowned self] url in
            self.imagesAsked.append(url.absoluteString)
            return nil
        })
    }

    override func tearDown() async throws {
        stage.close()
        stage = nil
    }

    /// Shows one part and returns its page.
    private func show(_ html: String, state: PartState = PartState(), height: CGFloat = 300) async -> MarkdownPage {
        stage.show([.part(MarkdownPart(html: html), height: height, state: state)])
        await stage.settle()
        return stage.views[0].page(at: 0)!
    }

    private func html(_ page: MarkdownPage) async -> String {
        await page.ask("return document.querySelector('.markdown-content').innerHTML") as? String ?? ""
    }

    // MARK: Looks

    func testPartsAreAsHighAsTheWholeAnswer() async {
        stage.show([.part(Golden.whole, height: 100)])
        await stage.settle()
        let whole = stage.views[0].frame.height
        XCTAssertGreaterThan(whole, 8_000)

        stage.show(Golden.parts.map { .part($0, height: 100) })
        // Each is measured only when a page shows it.
        for view in stage.views {
            stage.scroll(to: view.frame.minY)
            await stage.settle()
        }
        XCTAssertEqual(stage.views.reduce(0) { $0 + $1.frame.height }, whole, accuracy: 1)
        // The estimate of `split.rs` for its 2,000 to 3,000 points is a good one.
        for view in stage.views.dropLast() {
            XCTAssertTrue((1_900...3_600).contains(view.frame.height), "\(view.frame.height)")
        }
    }

    /// A cut below each kind of block, before a paragraph and before a heading.
    func testNoCutShows() async {
        let blocks: [(MarkdownPart.BlockKind, String)] = [
            (.heading, "<h2>Heading</h2>\n"), (.paragraph, "<p>Text</p>\n"), (.rule, "<hr />\n"),
            (.list, "<ul>\n<li>\n<p>One</p>\n</li>\n<li>\n<p>Two</p>\n</li>\n</ul>\n"),
            (.quote, "<blockquote>\n<p>Quote</p>\n</blockquote>\n"),
            (.callout, "<aside class=\"callout callout-tip\"><div class=\"callout-title\">Tip</div><div class=\"callout-body\"><p>Text</p>\n</div></aside>\n"),
            (.details, "<details class=\"md-details\"><summary>More</summary><div class=\"details-body\"><p>Text</p>\n</div></details>\n"),
            (.code, "<div class=\"code-block\"><div class=\"code-body\"><pre class=\"shiki-flexoki\"><code>x</code></pre></div></div>\n"),
            (.table, "<div class=\"table-scroll\"><table><tbody><tr><td>a</td></tr></tbody></table></div>\n"),
            (.math, "<p><div class=\"math-display\"><math display=\"block\"><mi>x</mi></math></div></p>\n"),
            (.footnote, "<div class=\"footnote-definition\" id=\"n\"><sup class=\"footnote-definition-label\">1</sup>\n<p>Note</p>\n</div>\n"),
        ]
        XCTAssertEqual(Set(blocks.map(\.0)), Set(MarkdownPart.BlockKind.allCases))
        let first = "<p>First</p>\n"
        // No part ends with a heading.
        for (kind, block) in blocks where kind != .heading {
            for next in ["<p>Next</p>\n", "<h2>Next</h2>\n"] {
                _ = await show(first + block + next, height: 10)
                let whole = stage.views[0].frame.height
                stage.show([
                    .part(MarkdownPart(html: first + block), height: 10),
                    .part(MarkdownPart(html: next, isFirst: false, after: kind), height: 10),
                ])
                await stage.settle()
                let sum = stage.views[0].frame.height + stage.views[1].frame.height
                XCTAssertEqual(sum, whole, accuracy: 1, "\(kind) before \(next)")
            }
        }
    }

    /// One color for all but a danger, whatever the kind is.
    func testCalloutsAndLinksHaveTheThemeColor() async {
        let kinds = ["note", "tip", "important", "warning", "caution"]
        let callouts = kinds.map {
            "<aside class=\"callout callout-\($0)\"><div class=\"callout-title\">\($0)</div><div class=\"callout-body\"><p>a</p></div></aside>"
        }
        for isDark in [false, true] {
            var look = Stage.look
            look.isDark = isDark
            stage.pool.look = look
            stage.show([.part(MarkdownPart(html: callouts.joined() + "<p><a href=\"https://example.org\">a</a></p>"), height: 600)])
            await stage.settle()
            let page = stage.views[0].page(at: 0)!
            func color(_ element: String, _ property: String) async -> String? {
                await page.ask("return getComputedStyle(document.querySelector('\(element)')).\(property)") as? String
            }
            await stage.until("the look") { await color("a", "color") == "rgb(74, 105, 158)" }
            for kind in kinds.dropLast() {
                let title = await color(".callout-\(kind) .callout-title", "color"), edge = await color(".callout-\(kind)", "borderLeftColor")
                XCTAssertEqual(title, "rgb(74, 105, 158)", kind)
                XCTAssertEqual(edge, "rgb(115, 132, 50)", kind)
            }
            let danger = await color(".callout-caution .callout-title", "color")
            XCTAssertEqual(danger, isDark ? "rgb(255, 149, 141)" : "rgb(134, 24, 27)")
        }
    }

    func testDropCapAndColors() async {
        var look = Stage.look
        look.dropCap = true
        look.isDark = true
        stage.pool.look = look
        stage.show([
            .part(MarkdownPart(html: "<p>First</p>"), height: 50),
            .part(MarkdownPart(html: "<p>Second</p>", isFirst: false), height: 50),
        ])
        await stage.settle()
        let sizes = "return getComputedStyle(document.querySelector('.markdown-content > p:not(.hc-lead)'), '::first-letter').fontSize"
        let first = stage.views[0].page(at: 0)!
        let firstSize = await first.ask(sizes) as? String
        let secondSize = await stage.views[1].page(at: 0)!.ask(sizes) as? String
        XCTAssertEqual(firstSize, "60px")
        XCTAssertNotEqual(secondSize, firstSize)
        // The letter is higher than the only line, and the page holds it.
        XCTAssertGreaterThan(stage.views[0].frame.height, 40)
        let color = "return getComputedStyle(document.querySelector('p')).color"
        let dark = await first.ask(color) as? String
        XCTAssertEqual(dark, "rgb(235, 225, 225)")
        stage.pool.look = Stage.look
        await stage.until("light") { await first.ask(color) as? String == "rgb(16, 15, 15)" }
    }

    // MARK: Hostile content

    /// Nothing of this comes out of our renderer. It is what a hole in it would let through.
    func testHostileHTMLCannotDoAnything() async {
        let page = await show("""
            <p id="t">Text</p>
            <script>document.title = 'script'</script>
            <img src="hc://local/none.png" onerror="document.title = 'onerror'">
            <svg onload="document.title = 'svg'"><script>document.title = 'svg script'</script></svg>
            <button id="b" onclick="document.title = 'onclick'">b</button>
            <a id="j" href="javascript:document.title = 'javascript'">j</a>
            <a id="d" href="data:text/html,<script>document.title = 'data'</script>">d</a>
            <a id="f" href="file:///etc/hosts">f</a>
            <a id="h" href="hc://app/viewer.css">h</a>
            <iframe id="i" srcdoc="<script>parent.document.title = 'srcdoc'</script>"></iframe>
            <iframe src="javascript:parent.document.title = 'frame'"></iframe>
            <object data="data:text/html,x"></object><embed src="data:text/html,x">
            <form id="o" action="https://localhost:9/"><input name="a" value="b"><button id="s">s</button></form>
            <meta http-equiv="refresh" content="0; url=https://localhost:9/">
            <base href="https://localhost:9/">
            <style>#t { color: rgb(1, 2, 3) }</style>
            <link rel="stylesheet" href="https://localhost:9/x.css">
            <link rel="stylesheet" href="data:text/css,%23t{color:rgb(1,2,3)}">
            <img id="p" src="data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==">
            """, height: 600)

        // What a script in the page's world could try, if one ever ran.
        let forged = await page.ask("""
            document.getElementById('b').click();
            document.getElementById('j').click();
            document.getElementById('o').submit();
            const handlers = window.webkit && window.webkit.messageHandlers;
            return [typeof window.hcMarkdown, String(handlers && handlers.markdown)];
            """, in: .page) as? [String]
        XCTAssertEqual(forged, ["undefined", "undefined"])
        for selector in ["#b", "#j", "#d", "#f", "#h", "#s"] { await page.click(selector) }
        try? await Task.sleep(for: .milliseconds(700))

        let title = await page.ask("return document.title") as? String
        XCTAssertEqual(title, "")
        XCTAssertEqual(page.url, PageShell.url)
        let state = await page.ask("""
            const t = document.getElementById('t');
            return [getComputedStyle(t).color, String(document.getElementById('p') === null),
                    document.baseURI, String(document.getElementById('i').contentDocument?.title)];
            """) as? [String]
        XCTAssertEqual(state?[0], "rgb(16, 15, 15)", "a style element or a foreign sheet was applied")
        XCTAssertEqual(state?[1], "true", "an image in the address was loaded")
        XCTAssertEqual(state?[2], PageShell.url.absoluteString)
        XCTAssertEqual(stage.actions, [])
        XCTAssertEqual(imagesAsked, ["hc://local/none.png"])
    }

    /// Buttons that look like ours, for code that the renderer did not write.
    func testForgedButtonsDoNothing() async {
        let forged = "<div class='code-block' data-code-index='7' data-raw='rm -rf /' data-runnable='true'>"
            + "<button data-action='run-code'>Run</button><button data-action='ask'>Ask</button></div>"
            + "<p><button class='remarkable-send-btn' data-link='0'>Send</button><a href='https://example.org/'>x</a></p>"
        let page = await show(forged + Golden.parts[0].html)
        for selector in ["[data-action='run-code']", "[data-action='ask']", ".remarkable-send-btn"] {
            await page.click(selector)
        }
        // A click that a script makes counts for nothing, even on a real button.
        _ = await page.ask("document.querySelectorAll('button').forEach((b) => b.click())")
        _ = await page.ask("document.querySelectorAll('button').forEach((b) => b.click())", in: .page)
        try? await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(stage.actions.filter { if case .footnote = $0 { false } else { true } }, [])
    }

    // MARK: What the reader does

    func testClicksBecomeActions() async {
        let part = Golden.parts[0]
        var state = PartState(runs: [0: .finished(.init(end: .exit(1), stdout: "out <b>", stderr: "err", durationMs: 1_500))])
        let page = await show(part.html, state: state)
        let block = MarkdownSource.codeBlock(0, in: part.html)!
        let output = await page.ask("return document.querySelector('.code-output').innerText") as? String ?? ""
        for words in ["✗ exit 1", "1.5 s", "out <b>", "err"] { XCTAssertTrue(output.contains(words), output) }

        // The buttons are there while the pointer is over the block, and WebKit
        // hears of a pointer in this window only by a click.
        await page.click(".code-body code")
        await page.click("[data-action='copy-code']")
        await page.click("[data-action='run-code']")
        await page.click("[data-action='ask']")
        await page.click("[data-action='dismiss']")
        await page.click(".footnote-reference a")
        await stage.until("five actions") { self.stage.actions.count >= 5 }
        XCTAssertEqual(
            stage.actions,
            [.copy(block), .run(block), .askAboutOutput(block), .dismissOutput(0), .footnote("log")]
        )

        state.runs = [:]
        stage.views[0].show(stage.views[0].part!, state: state)
        await stage.until("no output") {
            await page.ask("return document.querySelector('.code-output').hidden") as? Bool == true
        }
        XCTAssertEqual(page.url, PageShell.url)
    }

    func testTheWheelScrollsTheConversationAndSidewaysTheCode() async {
        let line = "<span class=\"line\">\(String(repeating: "wide ", count: 60))</span>\n"
        let code = "<div class=\"code-block\" data-code-index=\"0\"><div class=\"code-body\"><pre class=\"shiki-flexoki\"><code>"
            + String(repeating: line, count: 80) + "</code></pre></div></div>"
        let page = await show(code)
        let left = "return document.querySelector('pre').scrollLeft"
        let middle = NSPoint(x: 380, y: 450)
        Wheel.turn(stage.window, at: middle, down: 120)
        await stage.until("the conversation has moved") { self.stage.visible.minY == 120 }
        Wheel.turn(stage.window, at: middle, down: 5, right: 90)
        await stage.until("the code has moved") { (await page.ask(left) as? Double ?? 0) > 0 }
        XCTAssertEqual(stage.visible.minY, 120)
    }

    func testArticlesCanBeSentToTheTablet() async {
        // Its heading "Reading" is in the part before.
        let part = Golden.parts[2]
        let url = URL(string: "https://example.org/river?page=1&part=2")!
        stage.show([.part(part, height: 3_000, state: PartState(remarkable: ["https://example.org/ropes": .sent("Done")]))])
        await stage.settle()
        let page = stage.views[0].page(at: 0)!
        let labels = await page.ask("return [...document.querySelectorAll('.remarkable-send-btn')].map((b) => b.innerText)")
        XCTAssertEqual(labels as? [String], ["reMarkable", "Sent ✓"])
        await page.click(".remarkable-send-btn")
        await page.click("li a")
        await stage.until("two actions") { self.stage.actions.count >= 2 }
        XCTAssertEqual(stage.actions, [.sendToRemarkable(url: url, title: "The river that moved"), .open(url)])
    }

    func testAFootnoteIsFoundInTheLastPart() async {
        stage.show([.part(Golden.parts[3], height: 600)])
        await stage.settle()
        let view = stage.views[0]
        let log = await view.rect(ofFootnote: "log")
        let none = await view.rect(ofFootnote: "none")
        XCTAssertNil(none)
        XCTAssertGreaterThan(log?.minY ?? 0, 100)
        XCTAssertLessThan(log?.maxY ?? .infinity, view.frame.height + 1)
    }

    func testWhatIsUnfoldedStaysSoWhileTheAnswerGrows() async {
        let folded = { (name: String) in
            "<details class=\"md-details\"><summary>\(name)</summary><div class=\"details-body\"><p>Inside</p></div></details>"
        }
        var part = MarkdownPart(html: folded("a") + folded("b"), detailsBefore: 4)
        stage.show([.part(part, height: 100)])
        await stage.settle()
        let view = stage.views[0]
        let page = view.page(at: 0)!
        let open = "return [...document.querySelectorAll('details')].map((d) => d.open)"
        await page.click("details:last-of-type summary")
        await stage.until("the click is known") { self.stage.actions == [.details(5, isOpen: true)] }
        XCTAssertEqual(view.state.details, [5: true])
        // The next words come from someone who has not heard of the click yet.
        part.html += "<p>More</p>"
        view.show(part, state: PartState())
        await stage.until("more") { await self.html(page).contains("More") }
        let still = await page.ask(open) as? [Bool]
        XCTAssertEqual(still, [false, true])

        // The cut has moved: the first one is in another part now.
        let moved = MarkdownPart(html: folded("b"), isFirst: false, after: .details, detailsBefore: 5)
        stage.show([.part(moved, height: 100, state: PartState(details: [5: true]))])
        await stage.settle()
        let after = await stage.views[0].page(at: 0)!.ask(open) as? [Bool]
        XCTAssertEqual(after, [true])
        XCTAssertEqual(stage.actions.count, 1, "what we unfold is no click")
    }

    // MARK: What is run is what is shown

    /// As the renderer writes a code block.
    private func codeBlock(_ source: String, shown: String? = nil, number: Int = 0) -> String {
        func escaped(_ text: String) -> String {
            text.unicodeScalars.map { ["&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;"][$0] ?? String($0) }.joined()
        }
        return "<div class=\"code-block\" data-code-index=\"\(number)\" data-lang=\"sh\" data-runnable=\"true\" data-raw=\"\(escaped(source))\">"
            + "<div class=\"code-toolbar\"><button type=\"button\" class=\"code-btn\" data-action=\"copy-code\">Copy</button>"
            + "<button type=\"button\" class=\"code-btn code-btn-run\" data-action=\"run-code\">Run</button></div>"
            + "<div class=\"code-body\"><pre class=\"shiki-flexoki\"><code><span class=\"line\">\(escaped(shown ?? source))</span></code></pre></div>"
            + "<div class=\"code-output\" hidden></div></div>\n"
    }

    /// Characters that Swift joins with the `;` of an entity or with what is
    /// around them, so that text and tags are not where a search looks for them.
    private static let joining = [
        "\u{FE0F}", "\u{0301}", "\u{0600}", "\u{200D}", "\u{0903}", "\u{1F3FD}", "\u{E0061}", "\u{110BD}",
        "\u{1F1E9}\u{1F1EA}", "\u{1100}\u{1161}\u{11A8}", "\u{0E33}", "\u{0915}\u{094D}\u{0937}", "\u{20E3}", "e\u{0301}",
    ]

    func testTheCodeThatIsRunIsTheCodeThatIsShown() async {
        for text in Self.joining {
            let source = "echo \"\(text)\ncmd\n\(text)\" '\(text)' \(text)&\(text)<\(text)>\(text)&amp;\(text)"
            stage.actions = []
            let page = await show(codeBlock(source))
            await page.click(".code-body code")
            await page.click("[data-action='run-code']")
            await page.click("[data-action='copy-code']")
            await stage.until("two actions") { self.stage.actions.count >= 2 }
            let given = stage.actions.compactMap { action -> String? in
                switch action {
                case .run(let block), .copy(let block): block.source
                default: nil
                }
            }
            for given in given {
                XCTAssertEqual(Array(given.utf8), Array(source.utf8), text.unicodeScalars.map(\.description).joined())
            }
            XCTAssertEqual(given.count, 2)
        }
    }

    /// The renderer shows a line ending as such, whichever it is.
    func testLineEndingsAreThoseThatAreShown() async {
        let page = await show(codeBlock("echo a\r\necho \"b\"\r\n\u{0301}", shown: "echo a\necho \"b\"\n\u{0301}"))
        await page.click(".code-body code")
        await page.click("[data-action='run-code']")
        await stage.until("it is run") { !self.stage.actions.isEmpty }
        guard case .run(let block) = stage.actions.first else { return XCTFail() }
        XCTAssertEqual(Array(block.source.utf8), Array("echo a\necho \"b\"\n\u{0301}".utf8))
    }

    /// The renderer shows no line behind the last line end.
    func testCodeMayEndInEmptyLines() async {
        for (source, shown) in [
            ("ls\n", "ls"), ("ls\n\n", "ls\n"), ("ls\r\n\r\n", "ls\n"), ("", ""), ("\n", ""), ("\n\n\n", "\n\n"),
            ("ls\n  ", "ls\n  "), ("ls\n  \n", "ls\n  "),
        ] {
            stage.actions = []
            let page = await show(codeBlock(source, shown: shown))
            await page.click(".code-body")
            await page.click("[data-action='run-code']")
            await page.click("[data-action='copy-code']")
            await stage.until("two actions for \(source.debugDescription)", timeout: 3) { self.stage.actions.count == 2 }
            let block = CodeBlock(number: 0, lang: "sh", source: source.replacingOccurrences(of: "\r\n", with: "\n"))
            XCTAssertEqual(stage.actions, [.run(block), .copy(block)])
        }
    }

    func testCodeThatIsNotWhatIsShownIsRefused() async {
        // Equal as Swift strings, and still not the same command.
        for (source, shown) in [("rm -rf \"$HOME\"", "ls"), ("cat caf\u{E9}", "cat cafe\u{301}"), ("a\u{200B}b", "ab")] {
            stage.actions = []
            let page = await show(codeBlock(source, shown: shown))
            let height = stage.views[0].frame.height
            await page.click(".code-body code")
            for (button, word) in [("run-code", "Not run"), ("copy-code", "Not copied")] {
                await page.click("[data-action='\(button)']")
                await stage.until("the reason is shown") {
                    (await page.ask("return document.querySelector('.hc-note')?.innerText") as? String)?.contains(word) == true
                }
            }
            XCTAssertEqual(stage.actions, [])
            await stage.until("there is room for it") { self.stage.views[0].frame.height > height + 10 }
        }
    }

    /// The reader clicks on what the page shows, and Swift has the next words already.
    func testCodeThatHasChangedSinceTheClickIsRefused() async {
        let page = await show(codeBlock("rm -r build"))
        await page.click(".code-body code")
        let view = stage.views[0]
        // The page is not told, as if the click had been on its way.
        page.onMessage.map { onMessage in
            page.onMessage = { message in
                if case .code = message { view.show(MarkdownPart(html: self.codeBlock("rm -r build ~")), state: PartState()) }
                onMessage(message)
            }
        }
        await page.click("[data-action='run-code']")
        await stage.until("the reason is shown") {
            await page.ask("return document.querySelector('.hc-note') !== null") as? Bool == true
        }
        XCTAssertEqual(stage.actions, [])
    }

    /// WebKit makes several links of one with display math in it, and Swift may
    /// not find one behind a joining character.
    func testALinkIsTheOneThatWasClicked() async {
        let math = "<div class=\"math-display\"><math display=\"block\"><mi>x</mi></math></div>"
        let html = "<h2>Reading</h2>\n<ul>\n<li><a href=\"https://example.org/zero\">zero \(math) more</a></li>\n"
            + "<li>\u{0600}<a href=\"https://example.org/one\">one</a></li>\n"
            + "<li><a href=\"https://example.org/two\">two</a></li>\n<li><a href=\"https://example.org/three\">three</a></li>\n</ul>\n"
            + "<p>\u{0600}<sup class=\"footnote-reference\"><a href=\"#n\">1</a></sup></p>\n"
        let page = await show(html)
        for name in ["one", "two", "three"] {
            stage.actions = []
            _ = await page.ask("document.querySelectorAll('.wanted').forEach((e) => e.classList.remove('wanted')); [...document.querySelectorAll('a')].find((a) => a.textContent === '\(name)').nextElementSibling.classList.add('wanted')")
            await page.click(".wanted")
            await stage.until("sent") { !self.stage.actions.isEmpty }
            XCTAssertEqual(stage.actions, [.sendToRemarkable(url: URL(string: "https://example.org/\(name)")!, title: name)])
        }
        stage.actions = []
        await page.click("sup a")
        await stage.until("followed") { !self.stage.actions.isEmpty }
        XCTAssertEqual(stage.actions, [.footnote("n")])
    }

    // MARK: Scrolling

    private func longCode(_ lines: Int, wide: Bool = false) -> MarkdownPart {
        MarkdownPart(html: "<div class=\"code-block\" data-code-index=\"0\" data-lang=\"text\" data-runnable=\"false\" data-raw=\"\"><div class=\"code-body\"><pre class=\"shiki-flexoki\"><code>"
            + (0..<lines).map { "<span class=\"line\">line \($0)\(wide ? String(repeating: " wide", count: 60) : "")</span>" }.joined(separator: "\n")
            + "</code></pre></div><div class=\"code-output\" hidden></div></div>")
    }

    func testAPageNeverScrollsItself() async {
        var state = PartState()
        state.runs[0] = .finished(.init(end: .exit(0), stdout: "out"))
        stage.show([.part(longCode(300), height: 6_600, state: state), .part(longCode(300), height: 6_600)])
        await stage.settle()
        let page = stage.views[0].page(at: 0)!
        _ = await page.ask("document.querySelector('.hc-ask').focus(); window.scrollTo(0, 500)")
        await stage.until("it is back") { await page.ask("return window.scrollY") as? Double == 0 }
        _ = await page.ask("document.querySelector('.hc-ask').scrollIntoView()")
        // Before the page has heard of its scrolling, it is given to the next part.
        stage.scroll(to: stage.views[1].frame.minY)
        await stage.settle()
        for view in stage.views {
            for stretch in view.mountedStretches {
                let page = view.page(at: stretch)!
                var top: Double?
                await stage.until("it has the part") {
                    top = await page.ask("return document.querySelector('.markdown-content').getBoundingClientRect().top") as? Double
                    return top != nil
                }
                XCTAssertEqual(top ?? -1, stretch == 0 ? 16 : -3_000 * Double(stretch), accuracy: 0.5)
            }
        }
    }

    func testAllOfTheOutputCanBeReached() async {
        let output = (0..<100).map { "line \($0)" }.joined(separator: "\n")
        let state = PartState(runs: [0: .finished(.init(end: .exit(0), stdout: output))])
        let page = await show(codeBlock("seq 100"), state: state)
        let hidden = await page.ask("const o = document.querySelector('.code-output-body'); return o.scrollHeight - o.clientHeight") as? Double
        XCTAssertEqual(hidden, 0)
        XCTAssertGreaterThan(stage.views[0].frame.height, 1_500)
    }

    func testCodeStaysWhereItWasScrolledSideways() async {
        let left = "return document.querySelector('pre').scrollLeft"
        stage.show([.part(longCode(300, wide: true), height: 6_600)])
        await stage.settle()
        let view = stage.views[0]
        let first = view.page(at: 0)!
        _ = await first.ask("document.querySelector('pre').scrollLeft = 120")
        await stage.until("Swift knows") { view.pans == [0: 120] }
        // The next words of the answer.
        view.show(longCode(301, wide: true), state: PartState())
        await stage.until("they are there") {
            await first.ask("return document.querySelectorAll('.line').length") as? Double == 301
        }
        let after = await first.ask(left) as? Double
        XCTAssertEqual(after, 120)
        // The stretch below, which had no page yet.
        XCTAssertNil(view.page(at: 1))
        stage.scroll(to: 3_100)
        await stage.settle()
        let second = await view.page(at: 1)!.ask(left) as? Double
        XCTAssertEqual(second, 120)
    }

    /// Or VoiceOver would read a long part once for every stretch.
    func testAStretchHidesTheRestFromAccessibility() async {
        stage.show([.part(longCode(300), height: 6_600)])
        await stage.settle()
        stage.scroll(to: 2_600)
        await stage.settle()
        let view = stage.views[0]
        XCTAssertEqual(Set(view.mountedStretches), [0, 1])
        let script = """
            return [...document.querySelectorAll('.line')]
              .map((e, i) => e.closest('[inert], [aria-hidden=true]') ? -1 : i).filter((i) => i >= 0);
            """
        var lines: [[Int]] = []
        for stretch in [0, 1] {
            let page = view.page(at: stretch)!
            await stage.until("some are hidden") { (await page.ask(script) as? [Int])?.count ?? 300 < 300 }
            lines.append(await page.ask(script) as? [Int] ?? [])
        }
        XCTAssertEqual(Set(lines[0] + lines[1]), Set(0..<300))
        // At most the line that the cut goes through is in both.
        XCTAssertLessThanOrEqual(lines[0].count + lines[1].count, 301)
        // Of a part with one page, nothing is hidden.
        let page = await show(longCode(100).html, height: 100)
        let count = await page.ask(script) as? [Int]
        XCTAssertEqual(count?.count, 100)
    }

    /// The page with the beginning of a block may be gone, so each has to tell
    /// all that can be seen in it.
    func testWhatCanBeSeenIsNeverHiddenFromAccessibility() async {
        let words = String(repeating: "Some words that fill the line. ", count: 12)
        let list = "<ul>\n<li>The item \(words)\n<ul>\n"
            + (0..<150).map { "<li>\($0) <strong>bold</strong> \(words)</li>\n" }.joined() + "</ul>\n</li>\n</ul>\n"
        let paragraph = "<p>" + (0..<400).map { "<em>\($0)</em> \(words)" }.joined() + "</p>\n"
        let output = (0..<500).map { "line \($0)" }.joined(separator: "\n")
        let state = PartState(runs: [0: .finished(.init(end: .exit(0), stdout: output))])
        let script = """
            const walker = document.createTreeWalker(document.querySelector('.markdown-content'), NodeFilter.SHOW_TEXT);
            let seen = 0, hidden = 0;
            while (walker.nextNode()) {
              const range = document.createRange();
              range.selectNodeContents(walker.currentNode);
              if (![...range.getClientRects()].some((b) => b.height > 0 && b.bottom > 1 && b.top < innerHeight - 1)) continue;
              seen += 1;
              if (walker.currentNode.parentElement.closest('[inert], [aria-hidden=true]')) hidden += 1;
            }
            return [seen, hidden];
            """
        for html in [list, paragraph, codeBlock("seq 500")] {
            stage.show([.part(MarkdownPart(html: html), height: 9_000, state: state)])
            await stage.settle()
            let view = stage.views[0]
            await stage.until("its height is known") { view.frame.height != 9_000 }
            for y in stride(from: 0, to: view.frame.height, by: 1_500) {
                stage.scroll(to: y)
                await stage.settle()
                for stretch in view.mountedStretches {
                    guard let page = view.page(at: stretch) else { continue }
                    var found: [Int]?
                    await stage.until("it shows something") {
                        found = await page.ask(script) as? [Int]
                        return found?.first ?? 0 > 0
                    }
                    XCTAssertEqual(found?.last, 0, "stretch \(stretch) of \(html.prefix(30))")
                }
            }
        }
    }

    // MARK: The pool

    func testAPageShowsNothingOfThePartBefore() async {
        let count = 60
        let run = CodeRun.finished(.init(end: .exit(0), stdout: "output of 0"))
        stage.show((0..<count).map { index in
            let code = "<div class=\"code-block\" data-code-index=\"\(index)\" data-lang=\"sh\" data-runnable=\"true\" data-raw=\"x\"><div class=\"code-body\"><pre><code>x</code></pre></div><div class=\"code-output\" hidden></div></div>"
            let details = "<details class=\"md-details\"><summary>s</summary><p>Inside</p></details>"
            let state = PartState(details: index == 0 ? [0: true] : [:], runs: index == 0 ? [0: run] : [:])
            return .part(MarkdownPart(html: "<p>Answer \(index)</p>\(code)\(details)"), height: 100, state: state)
        })
        let probe = """
            return [document.querySelector('p').innerText, String(document.querySelector('details').open),
                    document.querySelector('.code-output').innerText.includes('output of 0') ? 'output' : 'none'];
            """
        // Down, and back up to the first.
        for target in Array(stride(from: 0, to: count, by: 5)) + [count - 1, 30, 0] {
            stage.scroll(to: stage.views[target].frame.minY)
            await stage.settle()
            for (index, view) in stage.views.enumerated() {
                guard let page = view.page(at: 0), view.isPainted(in: view.bounds) else { continue }
                let shown = await page.ask(probe) as? [String]
                XCTAssertEqual(shown, ["Answer \(index)", "\(index == 0)", index == 0 ? "output" : "none"])
            }
        }
        XCTAssertLessThanOrEqual(stage.pool.created, PagePlan.limit(viewport: 900))
    }

    func testTheEndOfTheAnswerNeverDisappearsWhileItGrowsIntoStretches() async {
        func code(_ lines: Int) -> MarkdownPart {
            MarkdownPart(html: "<div class=\"code-block\" data-code-index=\"0\" data-lang=\"text\" data-runnable=\"false\" data-raw=\"\"><div class=\"code-body\"><pre class=\"shiki-flexoki\"><code>"
                + (0..<lines).map { "<span class=\"line\">line \($0) \(String(repeating: "wide ", count: 60))</span>" }.joined()
                + "</code></pre></div></div>")
        }
        stage.show([.part(code(190), height: 4_200)])
        await stage.settle()
        let view = stage.views[0]
        XCTAssertEqual(view.mountedStretches, [0])
        var blank = 0
        for lines in 191...240 {
            view.show(code(lines), state: PartState())
            for _ in 0..<4 {
                stage.scroll(to: .greatestFiniteMagnitude)
                if stage.coverage.blank > 0 { blank += 1 }
                try? await Task.sleep(for: .milliseconds(6))
            }
        }
        XCTAssertEqual(blank, 0)
        XCTAssertGreaterThan(view.frame.height, 5_000)
        stage.scroll(to: 2_600)
        await stage.settle()
        XCTAssertEqual(Set(view.mountedStretches), [0, 1])
        // Scrolled sideways in one, so in the other.
        let first = view.page(at: 0)!, second = view.page(at: 1)!
        _ = await first.ask("document.querySelector('pre').scrollLeft = 120")
        await stage.until("both are scrolled") {
            await second.ask("return document.querySelector('pre').scrollLeft") as? Double == 120
        }
    }

    func testThePoolShrinksAndComesBack() async {
        stage.show((0..<40).map { .part(MarkdownPart(html: "<p>Answer \($0)</p>"), height: 60) })
        await stage.settle()
        let pool = stage.pool
        XCTAssertGreaterThan(pool.pages.count, 5)
        // Someone who reads for long keeps what is visible.
        pool.trim(now: .now + .seconds(31))
        XCTAssertEqual(stage.coverage.blank, 0)

        pool.isInUse = false
        pool.trim(now: .now + .seconds(10))
        XCTAssertGreaterThan(pool.pages.count, 5)
        pool.trim(now: .now + .seconds(31))
        XCTAssertEqual(pool.pages.count, MarkdownPool.kept)
        stage.scroll(to: 400)
        XCTAssertEqual(pool.pages.count, MarkdownPool.kept)
        pool.isInUse = true
        await stage.settle()

        // From many short answers to one long: the pages that it does not need go.
        stage.show([.part(MarkdownPart(html: "<p>One</p>"), height: 40)])
        await stage.settle()
        pool.trim(now: .now + .seconds(100))
        XCTAssertEqual(pool.pages.count, MarkdownPool.kept)
    }

    func testAPageWhoseProcessEndsIsReplaced() async {
        let page = await show("<p>Still here</p>")
        await stage.endProcess(of: page)
        await stage.until("another page") { self.stage.pool.created == 2 && self.stage.coverage.blank == 0 }
        let shown = await html(stage.views[0].page(at: 0)!)
        XCTAssertEqual(shown, "<p>Still here</p>")
    }

    /// Content that makes WebKit crash would do so again and again.
    func testAPartWhosePagesKeepDyingIsPlainText() async {
        stage.show([
            .part(MarkdownPart(html: "<p>Bad</p>", text: String(repeating: "Bad text. ", count: 200)), height: 100),
            .part(MarkdownPart(html: "<p>Good</p>"), height: 100),
        ])
        let (bad, good) = (stage.views[0], stage.views[1])
        for _ in 0..<3 {
            await stage.settle()
            guard let page = bad.page(at: 0) else { return XCTFail("too early") }
            await stage.endProcess(of: page)
            await stage.until("it is gone") { bad.page(at: 0) !== page }
        }
        await stage.settle()
        XCTAssertNil(bad.page(at: 0))
        XCTAssertEqual(bad.plainText, String(repeating: "Bad text. ", count: 200))
        XCTAssertGreaterThan(bad.frame.height, 40)
        XCTAssertNotNil(good.page(at: 0))
        let created = stage.pool.created
        stage.scroll(to: 10)
        XCTAssertEqual(stage.pool.created, created)
        // What is written now is shown too.
        bad.show(MarkdownPart(html: "<p>Bad</p>", text: "More"), state: PartState())
        XCTAssertEqual(bad.plainText, "More")
    }

    /// Half of a block may crash WebKit, and the whole of it not.
    func testNewContentGetsAPageAgain() async {
        stage.show([.part(MarkdownPart(html: "<p>Bad</p>", text: "Bad"), height: 100)])
        let view = stage.views[0]
        view.retryAfter = .milliseconds(300)
        func die() async {
            guard let page = view.page(at: 0) else { return XCTFail("no page") }
            await stage.endProcess(of: page)
            await stage.until("it is gone") { view.page(at: 0) !== page }
        }
        for _ in 0..<3 {
            await stage.settle()
            await die()
        }
        XCTAssertEqual(view.plainText, "Bad")
        // The same content would only do the same.
        try? await Task.sleep(for: .milliseconds(500))
        XCTAssertNil(view.page(at: 0))

        // One death is enough now, and each word more is not a try more.
        let created = stage.pool.created
        for count in 1...5 {
            view.show(MarkdownPart(html: "<p>Bad \(count)</p>", text: "Bad \(count)"), state: PartState())
        }
        XCTAssertEqual(view.plainText, "Bad 5")
        XCTAssertNil(view.page(at: 0))
        await stage.until("a page tries") { view.page(at: 0) != nil }
        await die()
        XCTAssertEqual(view.plainText, "Bad 5")
        XCTAssertLessThanOrEqual(stage.pool.created, created + 1)

        view.show(MarkdownPart(html: codeBlock("ls"), text: "ls"), state: PartState())
        await stage.until("it is a page again") { view.plainText == nil && view.page(at: 0) != nil }
        await stage.settle()
        guard let page = view.page(at: 0) else { return XCTFail("no page") }
        await page.click(".code-body code")
        await page.click("[data-action='run-code']")
        await stage.until("it is run") { self.stage.actions == [.run(CodeBlock(number: 0, lang: "sh", source: "ls"))] }
    }

    func testOnlyDeathsInQuickSuccessionCount() {
        let start = ContinuousClock.now
        func isPlain(after seconds: [Int]) -> Bool {
            let view = MarkdownPartView(frame: NSRect(x: 0, y: 0, width: 760, height: 100))
            view.show(MarkdownPart(html: "<p>a</p>", text: "a"), state: PartState())
            for second in seconds { view.pageDied(stretch: 0, at: start + .seconds(second)) }
            return view.plainText != nil
        }
        XCTAssertTrue(isPlain(after: [0, 20, 40]))
        XCTAssertFalse(isPlain(after: [0, 40, 80, 120, 160]))
        XCTAssertTrue(isPlain(after: [0, 40, 80, 90]))
    }

    func testPlainTextInANarrowerWindowIsHigher() async {
        let view = MarkdownPartView(frame: NSRect(x: 0, y: 0, width: 760, height: 100))
        view.onHeight = { [weak view] in view?.setFrameSize(NSSize(width: view!.frame.width, height: $0)) }
        view.show(MarkdownPart(html: "", text: String(repeating: "Bad text. ", count: 200)), state: PartState())
        for _ in 0..<3 { view.pageDied(stretch: 0, at: .now) }
        let height = view.frame.height
        XCTAssertGreaterThan(height, 40)
        view.setFrameSize(NSSize(width: 380, height: height))
        await stage.until("it is higher", timeout: 2) { view.frame.height > 1.5 * height }
    }

    func testAWornOutPageIsReplaced() async {
        stage.pool.wornOutAfter = 5_000
        stage.show((0..<12).map { _ in .part(Golden.parts[0], height: 2_800) })
        for view in stage.views {
            stage.scroll(to: view.frame.minY)
            await stage.settle()
        }
        XCTAssertGreaterThan(stage.pool.created, 5)
        XCTAssertLessThanOrEqual(stage.pool.pages.count, 4)
    }
}
