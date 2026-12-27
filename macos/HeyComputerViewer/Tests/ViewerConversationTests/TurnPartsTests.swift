import AppKit
import SwiftUI
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

@MainActor
final class TurnPartsTests: XCTestCase {
    private let copy = SharedCopy.fallback

    private func banners(_ status: String, _ error: String? = nil, reason: String? = nil, denied: [String] = []) -> [TurnBanners.Banner] {
        TurnBanners.banners(of: ViewerTurn(id: "1", status: status, errorMessage: error, failReason: reason, denied: denied), copy)
    }

    func testTheEndOfATurnIsSaidOnce() {
        XCTAssertEqual(banners("completed"), [])
        XCTAssertEqual(banners("running"), [])
        XCTAssertEqual(banners("cancelled"), [.cancelled("Cancelled")])
        XCTAssertEqual(banners("cancelled", "Request cancelled: The request was cancelled."), [.cancelled("Cancelled")])
        XCTAssertEqual(banners("cancelled", "Request cancelled: too slow"), [.cancelled("Cancelled · too slow")])
        XCTAssertEqual(banners("failed"), [.failed(title: "Could not answer", text: "")])
        XCTAssertEqual(banners("failed", "Network error: No route.\nTry again."), [.failed(title: "Network error", text: "No route.\nTry again.")])
        XCTAssertEqual(
            banners("failed", "a: b", reason: "limit_reached"), [.failed(title: "Could not answer · limit reached", text: "a: b")]
        )
        XCTAssertEqual(banners("completed", denied: ["a", "b"]), [.refused("a · b")])
        XCTAssertTrue(TurnBanners.isEmpty(ViewerTurn(id: "1")))
    }

    func testWhatAQuestionOffers() {
        XCTAssertEqual(TurnQuestion.options(of: PendingQuestion(question: "a", kind: "YES_NO"), copy), ["Yes", "No"])
        XCTAssertEqual(TurnQuestion.options(of: PendingQuestion(question: "a", kind: "yes_no", options: ["b"]), copy), ["b"])
        XCTAssertEqual(TurnQuestion.options(of: PendingQuestion(question: "a"), copy), [])
    }

    func testStepsAndTimes() {
        XCTAssertEqual([1, 3].map { TurnSteps.count($0, copy) }, ["1 step", "3 steps"])
        XCTAssertEqual(TurnSteps.text(of: StatusNote(atMs: 0, kind: "a", text: "a?", answer: " b ")), "a? → b")
        XCTAssertEqual(TurnSteps.text(of: StatusNote(atMs: 0, kind: "a", text: "a", answer: " ")), "a")
        XCTAssertEqual(TurnSteps.time(0), "")
        XCTAssertEqual([999, 8_440].map(TurnFooter.duration), ["999 ms", "8.4 s"])
        XCTAssertNil(TurnFooter.profile(of: ViewerTurn(id: "1", badge: "default")))
    }

    func testWhatHasNothingToSayTakesNoRoom() {
        func height(_ view: some View) -> CGFloat {
            NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: 720, height: 10_000)).height
        }
        XCTAssertEqual(height(TurnSteps(notes: [], label: nil, isOpen: true, toggle: {}, copy: copy)), 0)
        XCTAssertEqual(height(TurnBanners(turn: ViewerTurn(id: "1"), copy: copy)), 0)
        XCTAssertEqual(height(TurnQueue(messages: [], copy: copy)), 0)
        XCTAssertGreaterThan(height(TurnPrompt(turn: ViewerTurn(id: "1", prompt: "a"), copy: copy)), 20)
    }
}
