import Foundation
import ViewerShared
import XCTest

final class WaveMotionTests: XCTestCase {
    /// Also fails if the shared file loses a value that the wave needs.
    func testMovesAsTheSharedFileSays() throws {
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../assets/turn.json").standardizedFileURL
        let motion = try WaveMotion(turnLook: Data(contentsOf: file))

        XCTAssertEqual(motion.crossing(at: 0), 0, accuracy: 1e-9)
        XCTAssertEqual(motion.crossing(at: motion.crossingMs / 1000), 1, accuracy: 1e-9)
        XCTAssertEqual(motion.jump.lift(after: 0), 0, accuracy: 1e-9)
        XCTAssertGreaterThan(motion.jump.lift(after: 0.05), 0.2)
        XCTAssertEqual(motion.jump.lift(after: 3), 0, accuracy: 1e-3)
        // A step during a jump goes on from where the crest is.
        XCTAssertEqual(motion.jump.lift(after: 0, from: 0.4), 0.4, accuracy: 1e-9)
    }
}
