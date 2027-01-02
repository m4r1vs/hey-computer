import CoreGraphics
@testable import ViewerLook
import XCTest

final class LookTests: XCTestCase {
    /// Also fails if one of the shared files loses what this app needs of it.
    func testTheSharedFilesAreRead() {
        XCTAssertEqual(Look.face.outlines["cookie9"]?.count, 240)
        XCTAssertEqual(Look.turn.needsYou.dark.mark, .init(red: 0xd5 / 255, green: 0xcb / 255, blue: 1))
        XCTAssertFalse(FacePicture(Face(seed: 1, idle: .alive), size: 50).eyes.isEmpty)
    }

    /// Whatever happens and whenever: the face is never in another place from one picture to the next, and never
    /// there or gone at once.
    func testTheFaceNeverJumpsFromOnePictureToTheNext() {
        var chance = Chance(state: 3)
        var bar = WaveBar(seed: 3)
        let states: [WaveBar.State] = [.rest, .typing, .listening, .thinking, .question, .answering, .answer, .stopped, .away]
        for _ in 0..<300 {
            bar.show(states.randomElement(using: &chance)!)
            if Bool.random(using: &chance) { bar.step() }
            bar.setLine(.random(in: 0...300, using: &chance), glides: true)
            for _ in 0..<Int.random(in: 1...90, using: &chance) {
                let before = bar.place
                bar.advance(1 / 120)
                XCTAssertLessThan(abs(bar.place.nearness - before.nearness), 0.6)
                guard before.nearness > 0, bar.place.nearness > 0 else { continue }
                XCTAssertLessThan(hypot(bar.place.x - before.x, bar.place.y - before.y), 30, "\(bar.state)")
            }
        }
    }

    func testItIsUnderTheWaveUntilTheFirstWordsOfTheAnswer() {
        var bar = WaveBar(seed: 3)
        bar.show(.rest)
        bar.advance(2)
        XCTAssertEqual(bar.place.nearness, 1)
        bar.show(.thinking)
        bar.advance(2)
        for _ in 0..<100 {
            bar.advance(0.05)
            XCTAssertEqual(bar.place.nearness, 0)
        }
        bar.show(.answering)
        bar.advance(3)
        // A later step makes it hop, and no more.
        for _ in 0..<100 {
            bar.step()
            bar.advance(0.05)
            XCTAssertEqual(bar.place.nearness, 1)
        }
    }

    /// At rest there are only the few pictures of the drifting wave, and without motion none.
    func testItCostsNothingAtRest() {
        var bar = WaveBar(seed: 3)
        bar.show(.rest)
        bar.advance(Look.face.life.restAfterMs / 1000 + 20)
        var wait = 0.0
        for _ in 0..<600 {
            wait += bar.pace > 0.05 ? 0.1 : 0
            bar.advance(0.1)
        }
        XCTAssertGreaterThan(wait, 35, "of 60 seconds")
        bar.isStill = true
        XCTAssertEqual(bar.pace, .infinity)
    }
}
