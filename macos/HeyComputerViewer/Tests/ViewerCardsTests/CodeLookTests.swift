import SwiftUI
@testable import ViewerCards
@testable import ViewerShared
import XCTest

final class CodeLookTests: XCTestCase {
    func testCodeInACardHasTheSharedColorsAndSlant() throws {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../assets/code.json").standardizedFileURL
        let colors = try CodeColors(data: Data(contentsOf: file))
        for isDark in [false, true] {
            let line = CodeToken.allCases.map { CodeRun(token: $0, text: "\($0.rawValue) ") }
            var seen: [String: AttributedString.Runs.Run] = [:]
            let text = CodeView.text(line, colors, isDark: isDark)
            for token in CodeToken.allCases {
                let range = try XCTUnwrap(text.range(of: "\(token.rawValue) "))
                seen[token.rawValue] = text[range].runs.first
            }
            for token in CodeToken.allCases {
                let look = try XCTUnwrap(colors[token]), run = try XCTUnwrap(seen[token.rawValue])
                let rgb = look.rgb(isDark: isDark)
                XCTAssertEqual(run.foregroundColor, Color(red: rgb[0], green: rgb[1], blue: rgb[2]), token.rawValue)
                XCTAssertEqual(run.inlinePresentationIntent?.contains(.emphasized) ?? false, look.italic ?? false, token.rawValue)
                XCTAssertEqual(run.inlinePresentationIntent?.contains(.stronglyEmphasized) ?? false, look.bold ?? false, token.rawValue)
            }
        }
    }
}
