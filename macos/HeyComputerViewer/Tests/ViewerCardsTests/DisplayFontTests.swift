import AppKit
import XCTest
@testable import ViewerCards

final class DisplayFontTests: XCTestCase {
    private let system = NSFont.systemFont(ofSize: 40).familyName

    func testWithoutReformaACardIsInTheFontOfTheSystem() {
        for weight in [NSFont.Weight.regular, .semibold, .bold] {
            XCTAssertEqual(DisplayFont.font(40, weight, family: "NoSuchFont"), .systemFont(ofSize: 40, weight: weight))
            XCTAssertEqual(DisplayFont.font(for: "Bread", 40, weight, family: "NoSuchFont"), .systemFont(ofSize: 40, weight: weight))
        }
    }

    func testANameIsNeverInTwoFonts() throws {
        try XCTSkipIf(NSFont(name: "Reforma1969-Negra", size: 40) == nil, "Reforma 1969 is not installed")
        // The second Ü is a U and its dots.
        for name in ["Käsegrüße", "U\u{308}bergang", "Crème brûlée, 1969", "Hamburg → Bremen"] {
            XCTAssertEqual(DisplayFont.font(for: name, 40, .bold).fontName, "Reforma1969-Negra", name)
        }
        for name in ["Işıklı Börek", "Dvořák", "Борщ", "味噌汁"] {
            XCTAssertEqual(DisplayFont.font(for: name, 40, .bold).familyName, system, name)
        }
    }

    func testWhatReformaHasNotIsInTheFontOfTheSystem() throws {
        try XCTSkipIf(NSFont(name: "Reforma1969-Negra", size: 40) == nil, "Reforma 1969 is not installed")
        let line = CTLineCreateWithAttributedString(
            NSAttributedString(string: "a → b", attributes: [.font: DisplayFont.font(for: "a → b", 40, .bold)])
        )
        let families = try XCTUnwrap(CTLineGetGlyphRuns(line) as? [CTRun]).compactMap {
            ((CTRunGetAttributes($0) as NSDictionary)[NSAttributedString.Key.font] as? NSFont)?.familyName
        }
        XCTAssertEqual(Set(families), ["Reforma 1969", system])
    }

    func testTheNumbersOfACardAreAllAsHighAsCapitals() throws {
        try XCTSkipIf(NSFont(name: "Reforma1969-Blanca", size: 100) == nil, "Reforma 1969 is not installed")
        let font = DisplayFont.font(100, .regular, isNumber: true)
        for digit in 0...9 {
            let line = CTLineCreateWithAttributedString(NSAttributedString(string: "\(digit)", attributes: [.font: font]))
            let ink = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds)
            XCTAssertEqual(ink.minY, 0, accuracy: 1.5, "\(digit)")
            XCTAssertEqual(ink.maxY, font.capHeight, accuracy: 2.5, "\(digit)")
        }
    }
}
