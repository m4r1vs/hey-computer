@testable import HeyComputerViewer
import PDFKit
@testable import ViewerShared
import XCTest

@MainActor
final class ExportTests: XCTestCase {
    /// The page has no script and no net. Its font for formulas comes from the app.
    func testAPDFHasTheTextAndTheFontOfFormulas() async throws {
        let state = AppState(bridge: BridgeClient(binaryOverride: "/usr/bin/false"))
        let data = try await OffscreenPDFExporter().renderHTMLToPDF(html: """
            <!doctype html><html><head><style>
            @font-face { font-family: "Euler Math"; src: url("fonts/Euler-Math.otf") format("opentype"); }
            .m { font-family: "Euler Math"; }
            </style></head><body><p>Knots</p><p class="m">xyz</p><script>document.body.textContent = "no"</script></body></html>
            """, appState: state)
        let text = try XCTUnwrap(PDFDocument(data: data)?.string)
        XCTAssertTrue(text.contains("Knots"), text)
        XCTAssertNotNil(data.range(of: Data("+Euler-Math".utf8)))
    }
}
