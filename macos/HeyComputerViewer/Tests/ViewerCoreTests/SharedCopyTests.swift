import Foundation
import ViewerShared
import XCTest

final class SharedCopyTests: XCTestCase {
    private static func copyFileURL() -> URL {
        URL(fileURLWithPath: #filePath)
            .appendingPathComponent("../../../../../assets/copy.json")
            .standardizedFileURL
    }

    private static func collectStrings(_ value: Any, path: String = "", into out: inout [(String, String)]) {
        if let s = value as? String {
            out.append((path, s))
        } else if let dict = value as? [String: Any] {
            for (k, v) in dict.sorted(by: { $0.key < $1.key }) {
                let next = path.isEmpty ? k : "\(path).\(k)"
                collectStrings(v, path: next, into: &out)
            }
        } else if let arr = value as? [Any] {
            for (idx, v) in arr.enumerated() {
                collectStrings(v, path: "\(path)[\(idx)]", into: &out)
            }
        }
    }

    /// Fails if `assets/copy.json` drifts from `SharedCopy.fallback` or drops a field.
    func testMatchesSharedCopyJSONAndFallback() throws {
        let data = try Data(contentsOf: Self.copyFileURL())
        let decoded = try SharedCopy(data: data)

        XCTAssertEqual(SharedCopy.fallback, decoded, "SharedCopy.fallback must stay identical to assets/copy.json")
        XCTAssertEqual(decoded.brand.app, "Hey Computer")
        XCTAssertEqual(decoded.brand.ai, "Computer")
        XCTAssertEqual(decoded.windowTitle(""), "Hey Computer")
        XCTAssertEqual(decoded.windowTitle("   "), "Hey Computer")
        XCTAssertEqual(decoded.windowTitle("Hey Computer"), "Hey Computer")
        XCTAssertEqual(decoded.windowTitle("Morning Brief"), "Hey Computer — Morning Brief")
        XCTAssertEqual(
            decoded.defaultThinkingLabels,
            [
                "deep": "Pondering hard…",
                "carbon": "Diving deep into this rabbit hole…",
            ]
        )
    }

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
        let time = SharedCopy.fallback.time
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
        let list = SharedCopy.fallback.list
        XCTAssertEqual([0, 1, 3].map(list.waiting), ["", "1 needs your input", "3 need your input"])
        XCTAssertEqual([1, 6].map { list.turns($0) }, ["", "6 turns"])
    }

    /// Guards canonical branding and typography invariants across every string in `assets/copy.json`.
    func testBrandingInvariants() throws {
        let data = try Data(contentsOf: Self.copyFileURL())
        let root = try JSONSerialization.jsonObject(with: data, options: [])
        var entries: [(String, String)] = []
        Self.collectStrings(root, into: &entries)
        XCTAssertFalse(entries.isEmpty)

        for (keyPath, text) in entries {
            let lowered = text.lowercased()
            XCTAssertFalse(
                lowered.contains("ask hey computer"),
                "Disallowed phrase 'Ask Hey Computer' at \(keyPath): \(text)"
            )
            XCTAssertFalse(
                lowered.contains("ask the computer"),
                "Disallowed phrase 'Ask the Computer' at \(keyPath): \(text)"
            )
            XCTAssertFalse(
                lowered.contains("viewer"),
                "Disallowed word 'viewer' at \(keyPath): \(text)"
            )
            XCTAssertFalse(
                lowered.contains("assistant"),
                "Disallowed word 'assistant' at \(keyPath): \(text)"
            )
            XCTAssertFalse(
                text.contains("..."),
                "Use Unicode ellipsis '…' instead of '...' at \(keyPath): \(text)"
            )
        }
    }
}
