import AppKit
@testable import ViewerLook
import XCTest

final class LookTests: XCTestCase {
    /// Also fails if one of the shared files loses what this app needs of it.
    func testTheSharedFilesAreRead() {
        XCTAssertEqual(Look.face.outlines["cookie9"]?.count, 240)
        XCTAssertEqual(Look.turn.needsYou.dark.mark, .init(red: 0xd5 / 255, green: 0xcb / 255, blue: 1))
        XCTAssertFalse(FacePicture(Face(seed: 1), size: 50).eyes.isEmpty)
    }

    /// Wrong: asks the wave where the pointer is while it changes the wave, which ends the app.
    @MainActor func testTheFaceTakesThePointer() throws {
        let stage = ComposerStage()
        let view = SeatView(stage)
        view.frame = CGRect(x: 0, y: 0, width: 600, height: 60)
        func event(_ type: NSEvent.EventType) throws -> NSEvent {
            try XCTUnwrap(.mouseEvent(
                with: type, location: CGPoint(x: 40, y: 50), modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                eventNumber: 0, clickCount: 1, pressure: 1
            ))
        }
        try view.mouseMoved(with: event(.mouseMoved))
        try view.mouseDown(with: event(.leftMouseDown))
        try view.mouseDragged(with: event(.leftMouseDragged))
        try view.mouseUp(with: event(.leftMouseUp))
        _ = view.hitTest(CGPoint(x: 40, y: 50))
    }

    /// Whatever happens and whenever: the face is never in another place from one picture to the next, and never
    /// there or gone at once.
    func testTheFaceNeverJumpsFromOnePictureToTheNext() {
        var chance = Chance(state: 3)
        var bar = WaveBar(seed: 3)
        let states: [WaveBar.State] = [.rest, .typing, .thinking, .question, .answering, .answer, .stopped]
        for _ in 0..<300 {
            bar.show(states.randomElement(using: &chance)!)
            if Bool.random(using: &chance) { bar.step() }
            for _ in 0..<Int.random(in: 1...90, using: &chance) {
                let before = bar.place
                bar.advance(1 / 120 / Motion.speed)
                XCTAssertLessThan(abs(bar.place.nearness - before.nearness), 0.6)
                guard before.nearness > 0, bar.place.nearness > 0 else { continue }
                XCTAssertLessThan(hypot(bar.place.x - before.x, bar.place.y - before.y), 30, "\(bar.state)")
            }
        }
    }

    /// From the menu bar to its seat and back, also when a key interrupts it anywhere.
    func testTheFaceStaysInSightOnTheWayOfTheDrop() {
        var chance = Chance(state: 5)
        for round in 0..<200 {
            var drop = Drop()
            (drop.icon, drop.roof, drop.field) = (CGPoint(x: 1130, y: 20), 39, CGRect(x: 342, y: 110, width: 755, height: 90))
            func run(_ seconds: Double) {
                for _ in 0..<Int(seconds * 120) {
                    let before = drop.face(), had = drop.hasFace
                    if drop.step(1 / 120) == .packs { drop.take(from: CGPoint(x: 342 + 68, y: 96)) }
                    guard had, drop.hasFace, drop.body != nil else { continue }
                    let now = drop.face()
                    XCTAssertGreaterThan(now.nearness, 0.4, "round \(round)")
                    XCTAssertLessThan(hypot(now.x - before.x, now.y - before.y), 45, "round \(round)")
                }
            }
            drop.comeOut()
            XCTAssertEqual(drop.face().x, 1130, accuracy: 0.1)
            XCTAssertEqual(drop.face().y, 20, accuracy: 0.1)
            run(.random(in: 0...1, using: &chance))
            if Bool.random(using: &chance) {
                drop.becomeField(isQuick: Bool.random(using: &chance))
                run(1.2)
                XCTAssertNil(drop.body, "all of the composer")
                XCTAssertFalse(drop.hasFace, "the wave has it")
                drop.close(hasAnswer: false)
            } else {
                drop.leave()
            }
            run(1.5)
            XCTAssertFalse(drop.isMoving)
            XCTAssertEqual(drop.face().y, 20, accuracy: 0.5, "back in the menu bar")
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

    /// With the keyboard it lives on at rest. Without it there is no picture, and none for a pointer either that
    /// was there before, but it moves while Computer works.
    func testItHoldsStillAtRestWithoutTheKeyboard() {
        var bar = WaveBar(seed: 3)
        bar.show(.rest)
        bar.advance(60)
        XCTAssertLessThanOrEqual(bar.pace, 0.1)
        bar.point(at: CGPoint(x: 300, y: 20))
        bar.hasKeyboard = false
        bar.advance(5)
        XCTAssertEqual(bar.pace, .infinity)
        for state in [WaveBar.State.thinking, .answering] {
            bar.show(state)
            bar.advance(5)
            XCTAssertLessThan(bar.pace, 0.02, "\(state)")
        }
        for state in [WaveBar.State.answer, .question, .stopped, .typing, .rest] {
            bar.show(.thinking)
            bar.advance(2)
            bar.show(state)
            XCTAssertEqual(bar.pace, 0, "\(state) begins with the way out of the wave")
            bar.advance(10)
            XCTAssertEqual(bar.pace, .infinity, "\(state)")
            XCTAssertEqual(bar.place.nearness, 1, "\(state)")
        }
        bar.hasKeyboard = true
        XCTAssertLessThanOrEqual(bar.pace, 0.1)
        bar.isStill = true
        XCTAssertEqual(bar.pace, .infinity)
    }

    func testItsBodyHasAnotherShapeWithEveryBeatOfListening() {
        var face = Face(seed: 3)
        let usual = face.radii
        face.advance(20)
        XCTAssertEqual(face.radii, usual)
        face.mood = .listening
        var before = usual
        for _ in 0..<12 {
            face.advance(0.65)
            XCTAssertNotEqual(face.radii, before)
            before = face.radii
        }
        face.mood = .reading
        face.advance(2)
        XCTAssertEqual(face.radii, usual)
    }

    /// The drop never has the keyboard, and a face that is held there for a minute is no picture of one.
    func testItLivesInTheDrop() {
        var bar = WaveBar(seed: 3)
        bar.hasKeyboard = false
        bar.carry(.init(x: 0, y: 0))
        var looks: Set<Double> = []
        for _ in 0..<600 {
            bar.advance(0.02)
            looks.insert(bar.face.pupils.value.x)
        }
        XCTAssertGreaterThan(looks.count, 10)
        XCTAssertEqual(bar.state, .rest)
    }
}
