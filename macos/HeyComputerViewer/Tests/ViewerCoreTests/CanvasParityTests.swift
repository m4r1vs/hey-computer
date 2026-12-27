import Foundation
import JavaScriptCore
import ViewerShared
import XCTest

/// Runs the sequences of `Fixtures/Conversation` through `assets/canvas.js`, in JavaScriptCore with
/// a stand-in for the page (`Fixtures/canvas-page.js`). To be deleted with canvas.js.
final class CanvasParityTests: XCTestCase {
    /// canvas.js ends a sequence as its fixture says if, and only if, the fixture names no
    /// `divergence`. Apart from the words of a completed answer: canvas.js does not count them,
    /// which `word-count-after-done` stands for.
    func testCanvasEndsEachSequenceAsItsFixtureSaysUnlessItNamesADivergence() throws {
        let canvas = try Canvas()
        for sequence in try ConversationSequence.all() {
            let shown = try canvas.run(sequence)
            var expected = sequence.expect
            // What is missing is not on screen, and canvas.js does not know it.
            if var root = expected.objectValue {
                root["need"] = nil
                expected = .object(root)
            }
            if sequence.name != "word-count-after-done" { expected = Self.withoutUncountedWords(expected, shown) }
            let same = ConversationSequence.json(shown) == ConversationSequence.json(expected)
            if sequence.divergence == nil {
                XCTAssertTrue(same, "\(sequence.name): canvas.js shows \(ConversationSequence.json(shown))")
            } else {
                XCTAssertFalse(same, "\(sequence.name): canvas.js ends this one the same way")
            }
        }
    }

    /// `expected` without the word count of each item for which canvas.js has none.
    private static func withoutUncountedWords(_ expected: AnyCodable, _ shown: AnyCodable) -> AnyCodable {
        guard var root = expected.objectValue, let items = root["items"]?.arrayValue else { return expected }
        let theirs = shown["items"]?.arrayValue ?? []
        root["items"] = .array(items.enumerated().map { index, item in
            guard index < theirs.count, var turn = item["turn"]?.objectValue,
                  theirs[index]["turn"]?["wordCount"] == nil
            else { return item }
            turn["wordCount"] = nil
            return .object(["turn": .object(turn)])
        })
        return .object(root)
    }
}

private struct Canvas {
    private let sources: [String]

    init() throws {
        let tests = ConversationSequence.directory.deletingLastPathComponent()
        var root = tests
        for _ in 0 ..< 5 { root.deleteLastPathComponent() }
        let assets = root.appendingPathComponent("assets")
        let copy = try String(contentsOf: assets.appendingPathComponent("copy.json"), encoding: .utf8)
        let quoted = String(decoding: try JSONEncoder().encode(copy), as: UTF8.self)
        let page = try String(contentsOf: tests.appendingPathComponent("canvas-page.js"), encoding: .utf8)
        var canvas = try String(contentsOf: assets.appendingPathComponent("canvas.js"), encoding: .utf8)
        // Everything in canvas.js is private to one function, so what reads it has to be in there.
        let end = try XCTUnwrap(canvas.range(of: "})();", options: .backwards))
        canvas.insert(contentsOf: Self.inside, at: end.lowerBound)
        sources = ["var __COPY_JSON = \(quoted);", page, canvas, "__boot();"]
    }

    private static let inside = """
      globalThis.__hc = {
        state: state,
        stream: function () { return activeStreamRef; },
        column: function () { return readingColumn; },
        dispatch: handleHostEvent,
        shouldHide: shouldHideTurnPrompt,
        cleanPrompt: cleanDisplayPrompt
      };
      const __createTurnElement = createTurnElement;
      createTurnElement = function (turn, isStreaming, stepsOpen) {
        const refs = __createTurnElement(turn, isStreaming, stepsOpen);
        refs.article.__turn = turn;
        return refs;
      };
      const __renderTurnBanners = renderTurnBanners;
      renderTurnBanners = function (slot, turn, isStreaming) {
        if (slot && !slot.parentNode) slot.__bannerTurn = turn;
        return __renderTurnBanners(slot, turn, isStreaming);
      };

    """

    func run(_ sequence: ConversationSequence) throws -> AnyCodable {
        let context = try XCTUnwrap(JSContext())
        var thrown: [String] = []
        context.exceptionHandler = { _, error in thrown.append(error?.toString() ?? "?") }
        for source in sources { context.evaluateScript(source) }
        let events = String(decoding: try JSONEncoder().encode(sequence.events), as: UTF8.self)
        let shown = context.objectForKeyedSubscript("__run")?.call(withArguments: [events])?.toString() ?? ""
        thrown += context.objectForKeyedSubscript("__errors")?.toArray()?.map { "\($0)" } ?? []
        XCTAssertEqual(thrown, [], sequence.name)
        return try JSONDecoder().decode(AnyCodable.self, from: Data(shown.utf8))
    }
}
