import Foundation
import ViewerShared
import XCTest

final class SharedCopyTests: XCTestCase {
    /// The same cases as on the other hosts.
    func testDaysAndTimes() throws {
        struct Day: Decodable { let date: String, today: String, says: String }
        struct Ago: Decodable { let minutes: Int64, date: String, today: String, says: String }
        struct Elapsed: Decodable { let secs: Int, says: String }
        struct Cases: Decodable { let day: [Day], ago: [Ago], elapsed: [Elapsed] }
        let file = URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../tests/fixtures/copy-times.json")
            .standardizedFileURL
        let cases = try JSONDecoder().decode(Cases.self, from: Data(contentsOf: file))
        let time = SharedCopy.shared.time
        let now: Int64 = 1_798_560_000_000
        for one in cases.day {
            XCTAssertEqual(time.day(one.date, today: one.today), one.says)
        }
        for one in cases.ago {
            let said = time.ago(atMs: now - one.minutes * 60_000, nowMs: now, date: one.date, today: one.today)
            XCTAssertEqual(said, one.says)
        }
        for one in cases.elapsed {
            XCTAssertEqual(time.elapsed(one.secs), one.says)
        }
        let list = SharedCopy.shared.list
        XCTAssertEqual([0, 1, 3].map(list.waiting), ["", "1 needs your input", "3 need your input"])
        XCTAssertEqual([1, 6].map { list.turns($0) }, ["", "6 turns"])
    }
}
