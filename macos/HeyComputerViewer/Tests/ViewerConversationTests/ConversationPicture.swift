import AppKit
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

/// Pictures of a conversation, to judge its look:
///
/// ```sh
/// HC_CONVERSATION_PICTURES=<folder> swift test --package-path macos/HeyComputerViewer --filter ConversationPicture
/// ```
@MainActor
final class ConversationPicture: XCTestCase {
    func testDrawABrief() async throws {
        guard let folder = ProcessInfo.processInfo.environment["HC_CONVERSATION_PICTURES"] else {
            throw XCTSkip("set HC_CONVERSATION_PICTURES to a folder")
        }
        try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        let plan = try Made.widget("plan", "expand/day_plan")
        let album = try Made.widget("album", "expand/album_of_the_day")
        let brief = Made.turn(1, prompt: "Morning brief", segments: [
            Made.markdown("m0", """
                <h2>Good morning</h2><p>\(Made.prose(3))</p>
                <ul><li><strong>10:00</strong> The ferry leaves from the <a href="https://example.org/quay">north quay</a>.</li>
                <li><strong>14:30</strong> Tea with the riggers, bring the <code>blue</code> rope.</li></ul>
                """),
            Made.card(plan),
            Made.markdown("m1", "<h2>For the way</h2><p>\(Made.prose(2, from: 2))</p>", first: false),
            Made.card(album),
            Made.markdown("m2", "<h2>From the harbour</h2><p>\(Made.prose(4, from: 1))</p>", first: false),
        ], widgets: [plan, album])
        let second = Made.turn(2, prompt: "Which rope was it?", segments: [
            Made.markdown("m0", "<p>The <strong>blue</strong> one. \(Made.prose(2, from: 3))</p><blockquote><p>\(Made.prose(1))</p></blockquote>"),
        ])
        for isDark in [false, true] {
            let stage = ConversationStage(size: NSSize(width: 900, height: 2_100), isDark: isDark)
            defer { stage.close() }
            stage.load([brief, second], place: .y(0))
            XCTAssertTrue(stage.model.isShownNatively)
            await stage.settle()
            let png = try await stage.picture(background: isDark ? NSColor(red: 15 / 255, green: 10 / 255, blue: 9 / 255, alpha: 1)
                : NSColor(red: 1, green: 252 / 255, blue: 240 / 255, alpha: 1))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("brief-\(isDark ? "dark" : "light").png"))
        }
    }
}
