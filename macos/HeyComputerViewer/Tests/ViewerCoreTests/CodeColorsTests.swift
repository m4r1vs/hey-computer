import Foundation
import ViewerShared
import XCTest

final class CodeColorsTests: XCTestCase {
    private let file = URL(fileURLWithPath: #filePath)
        .appendingPathComponent("../../../../../assets/code.json").standardizedFileURL

    /// Fails if a kind of token has no look, or the file one for a kind nobody knows here.
    func testEveryKindOfTokenHasTheLookOfTheSharedFile() throws {
        let raw = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: [String: Any]])
        XCTAssertEqual(Set(raw.keys), Set(CodeToken.allCases.map(\.rawValue)))
        let colors = try CodeColors(data: Data(contentsOf: file))
        for token in CodeToken.allCases {
            let look = try XCTUnwrap(colors[token])
            XCTAssertEqual(look.light, raw[token.rawValue]?["light"] as? String)
            XCTAssertEqual(look.dark, raw[token.rawValue]?["dark"] as? String)
        }
        XCTAssertEqual(colors[.comment]?.italic, true)
        XCTAssertEqual(colors[.title]?.bold, true)
        XCTAssertNil(colors[.fn]?.bold)
    }

    func testAFileThatMissesOneIsRefused() throws {
        XCTAssertThrowsError(try CodeColors(data: Data(##"{"fg": {"light": "#100f0f", "dark": "#e6e5df"}}"##.utf8)))
        let broken = try String(contentsOf: file, encoding: .utf8).replacingOccurrences(of: "\"#abaaa6\"", with: "\"grey\"")
        XCTAssertThrowsError(try CodeColors(data: Data(broken.utf8)))
    }
}
