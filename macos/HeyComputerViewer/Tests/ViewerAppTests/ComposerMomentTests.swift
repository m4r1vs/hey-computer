@testable import HeyComputerViewer
import ViewerLook
import XCTest

final class ComposerMomentTests: XCTestCase {
    func testWhatTheFaceShows() {
        var ended = WaveBar.State.rest, last = ComposerMoment()
        func now(stopped: Bool = false, _ change: (inout ComposerMoment) -> Void) -> WaveBar.State {
            var next = last
            change(&next)
            ended = next.ended(ended, after: last, hasStopped: stopped)
            last = next
            return next.state(ended)
        }
        XCTAssertEqual(now { $0.hasText = true }, .typing)
        XCTAssertEqual(now { ($0.hasText, $0.isWorking) = (false, true) }, .thinking)
        XCTAssertEqual(now { ($0.isWorking, $0.isAsked) = (false, true) }, .question)
        XCTAssertEqual(now { $0.isHeard = true }, .listening, "a question is answered by voice as well")
        XCTAssertEqual(now { ($0.isHeard, $0.isAsked, $0.isWorking) = (false, false, true) }, .thinking)
        XCTAssertEqual(now { $0.isAnswering = true }, .answering)
        XCTAssertEqual(now { $0.isWorking = false }, .answer)
        XCTAssertEqual(now { $0.hasText = true }, .typing)
        XCTAssertEqual(now { $0.hasText = false }, .rest, "the answer is no news any more")
        XCTAssertEqual(now { $0.isWorking = true }, .thinking)
        XCTAssertEqual(now(stopped: true) { $0.isWorking = false }, .stopped)
        XCTAssertEqual(now { $0.isWorking = true }, .thinking)
        XCTAssertEqual(now { ($0.page, $0.isWorking) = (1, false) }, .rest, "another conversation was opened")
        XCTAssertEqual(now { $0.isShown = false }, .away)
    }
}
