import AppKit
@testable import HeyComputerViewer
import XCTest

@MainActor
final class WindowTests: XCTestCase {
    /// The title and the menu lie where the title bar of the system is, which must not take their clicks.
    func testTheTitleBarOfTheSystemLiesNotOverTheTitle() throws {
        let state = AppState(bridge: BridgeClient(binaryOverride: "/usr/bin/false"))
        let window = AppDelegate.makeWindow(state)
        window.setContentSize(NSSize(width: 1_000, height: 700))
        window.layoutIfNeeded()
        let page = try XCTUnwrap(window.contentView), frame = try XCTUnwrap(page.superview)
        func place(_ x: CGFloat) -> NSPoint { NSPoint(x: x, y: frame.bounds.height - 26) }
        for x in [CGFloat(140), 970] {
            XCTAssertTrue(try XCTUnwrap(frame.hitTest(place(x))).isDescendant(of: page), "\(x)")
        }
        let close = try XCTUnwrap(window.standardWindowButton(.closeButton))
        XCTAssertEqual(close.convert(close.bounds, to: nil).midY, place(0).y, accuracy: 1, "the buttons are at the height of the title")
    }
}
