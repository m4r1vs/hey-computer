import Foundation
import ViewerShared
import XCTest

final class BridgeModelsTests: XCTestCase {
    /// The four keys that the wallpaper script writes to `~/.theme/palette.json`.
    func testDecodesWallpaperPaletteFileWithoutTextColor() throws {
        func palette(_ rgb: String) throws -> WallpaperPalette {
            let json = ##"{"primary_hex":"#000000","secondary_hex":"#5b7f14","primary_rgb":"\##(rgb)","secondary_rgb":"91, 127, 20"}"##
            return try JSONDecoder().decode(WallpaperPalette.self, from: Data(json.utf8))
        }
        XCTAssertEqual(try palette("104, 38, 5").onPrimaryHex, "#FFFCF0")
        XCTAssertEqual(try palette("254, 232, 1").onPrimaryHex, "#100F0F")
    }

    func testDecodesViewerThreadAndTurnsCamelCase() throws {
        let json = #"""
        {
          "id": "thread-42",
          "title": "Morning Brief",
          "badge": "deep",
          "createdAt": "2026-12-21 08:00",
          "projectSlug": "daily-ops",
          "activeConversationId": 42,
          "dropCapHint": true,
          "turns": [
            {
              "id": "42",
              "turnId": 42,
              "conversationId": 42,
              "prompt": "Prepare my morning brief",
              "hidePrompt": true,
              "badge": "deep",
              "profile": "deep",
              "lane": "thread",
              "origin": "schedule",
              "status": "needs_attention",
              "scheduleId": 3,
              "scheduleName": "morning-brief",
              "projectSlug": "daily-ops",
              "createdAt": "2026-12-21 08:00",
              "durationMs": 2450,
              "readingTime": "2 min read",
              "wordCount": 310,
              "denied": ["rm -rf /tmp/demo"],
              "widgets": [
                {
                  "id": "w-1",
                  "kind": "day_plan",
                  "title": "Today's Plan",
                  "data": { "date": "2026-12-21", "mode": "workday", "count": 4 }
                }
              ],
              "statusNotes": [
                { "at_ms": 1700000001000, "kind": "status", "text": "Fetched calendar" }
              ],
              "pendingQuestion": {
                "question": "Block 14:00-16:00 for deep work?",
                "kind": "yes_no",
                "asked_at_ms": 1700000002000
              },
              "toolIcons": ["calendar", "mail"],
              "markdown": "# Morning Brief\n\nAll clear.",
              "html": "<div class=\"markdown-content\"><h1>Morning Brief</h1><p>All clear.</p></div>",
              "isMorningBrief": true,
              "dropCapHint": true
            }
          ]
        }
        """#

        let thread = try JSONDecoder().decode(ViewerThread.self, from: Data(json.utf8))
        XCTAssertEqual(thread.id, "thread-42")
        XCTAssertEqual(thread.projectSlug, "daily-ops")
        XCTAssertEqual(thread.activeConversationId, 42)
        XCTAssertTrue(thread.dropCapHint)
        XCTAssertEqual(thread.turns.count, 1)

        let turn = try XCTUnwrap(thread.turns.first)
        XCTAssertEqual(turn.turnId, 42)
        XCTAssertTrue(turn.hidePrompt)
        XCTAssertEqual(turn.status, "needs_attention")
        XCTAssertEqual(turn.scheduleId, 3)
        XCTAssertEqual(turn.scheduleName, "morning-brief")
        XCTAssertEqual(turn.durationMs, 2450)
        XCTAssertEqual(turn.wordCount, 310)
        XCTAssertEqual(turn.denied, ["rm -rf /tmp/demo"])
        XCTAssertEqual(turn.widgets.first?.kind, "day_plan")
        XCTAssertEqual(turn.widgets.first?.data["count"]?.intValue, 4)
        XCTAssertEqual(turn.statusNotes.first?.text, "Fetched calendar")
        XCTAssertEqual(turn.pendingQuestion?.kind, "yes_no")
        XCTAssertEqual(turn.toolIcons, ["calendar", "mail"])
        XCTAssertTrue(turn.isMorningBrief)
    }

    /// The tree of a card is kept as it came, also one that this app cannot read, and the cards
    /// beside it are not lost.
    func testKeepsTheTreeOfACardRaw() throws {
        var root = URL(fileURLWithPath: #filePath)
        while !FileManager.default.fileExists(atPath: root.appendingPathComponent("Cargo.toml").path) {
            guard root.path != "/" else { return XCTFail("no checkout above \(#filePath)") }
            root.deleteLastPathComponent()
        }
        var trees: [(String, AnyCodable)] = [("no tree", .string("broken"))]
        for dir in ["expand", "authored", "tolerant"] {
            let url = root.appendingPathComponent("tests/fixtures/widgets/\(dir)")
            let files = try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: nil)
            for file in files where file.pathExtension == "json" {
                let fixture = try JSONDecoder().decode(AnyCodable.self, from: Data(contentsOf: file))
                trees.append((file.lastPathComponent, try XCTUnwrap(fixture["view"])))
            }
        }
        XCTAssertGreaterThan(trees.count, 3)
        for (name, view) in trees {
            let sent = AnyCodable.array([
                .object(["id": .string("a"), "kind": .string("card"), "title": .string("A"), "view": view]),
                .object(["id": .string("b"), "kind": .string("card"), "title": .string("B")]),
            ])
            let widgets = try JSONDecoder().decode([WidgetSpec].self, from: JSONEncoder().encode(sent))
            XCTAssertEqual(widgets.map(\.id), ["a", "b"], name)
            XCTAssertEqual(widgets.map(\.view), [view, nil], name)
            XCTAssertEqual(
                try JSONDecoder().decode([WidgetSpec].self, from: JSONEncoder().encode(widgets)), widgets, name)
        }
    }

    func testDecodesViewerHistoryFeed() throws {
        let json = #"""
        {
          "activeThreads": [
            {
              "id": "turn-11",
              "turnId": 11,
              "conversationId": 10,
              "lane": "thread",
              "status": "waiting_coding",
              "profile": "deep",
              "projectSlug": "hey-computer",
              "elapsedSecs": 18,
              "title": "Scaffold macOS viewer",
              "request": "Create Swift package",
              "latestStatus": "Running swift test",
              "pendingQuestion": null,
              "createdAt": "2026-12-21 14:00",
              "isStt": false
            }
          ],
          "items": [
            {
              "id": "turn-9",
              "turnId": 9,
              "conversationId": 9,
              "turnCount": 3,
              "title": "Architecture Review",
              "request": "Compare IPC options",
              "prompt": "Compare IPC options",
              "snippet": "NDJSON over stdio...",
              "answerSnippet": "Use a persistent bridge process.",
              "badge": "deep",
              "profile": "deep",
              "lane": "thread",
              "origin": "typed",
              "isAutomated": false,
              "isStt": false,
              "createdAtMs": 1700000000000,
              "createdDate": "2026-12-21",
              "createdAt": "2026-12-21 12:30",
              "projectSlug": "hey-computer"
            }
          ]
        }
        """#

        let feed = try JSONDecoder().decode(ViewerHistoryFeed.self, from: Data(json.utf8))
        XCTAssertEqual(feed.activeThreads.count, 1)
        XCTAssertEqual(feed.activeThreads[0].status, "waiting_coding")
        XCTAssertEqual(feed.activeThreads[0].elapsedSecs, 18)
        XCTAssertEqual(feed.items.count, 1)
        XCTAssertEqual(feed.items[0].turnCount, 3)
        XCTAssertEqual(feed.items[0].projectSlug, "hey-computer")
    }

    func testDecodesViewerProjectDetailWithMixedRustSerdeCasing() throws {
        // Matches real Rust output: ViewerProjectDetail is camelCase while nested
        // ProjectSummary, ProjectSubpage, AgentProjectConfig, MemorySnapshot, and
        // CodingSessionRecord serialize in snake_case.
        let json = #"""
        {
          "summary": {
            "slug": "liquid-glass",
            "title": "Liquid Glass Viewer",
            "status": "active",
            "pinned": true,
            "work": false,
            "hub_path": "/vault/Projects/liquid-glass/README.md",
            "hub_rel_path": "Projects/liquid-glass/README.md",
            "project_dir": "/vault/Projects/liquid-glass",
            "project_dir_rel": "Projects/liquid-glass",
            "linear_project": ["HC-Mac"],
            "linear_issues": ["HC-101"],
            "repos": ["hey-computer"],
            "paths": ["~/Projects/hey-computer"],
            "expanded_paths": ["/Users/demo/Projects/hey-computer"],
            "tags": ["macos", "swiftui"],
            "aliases": ["mac-viewer"],
            "fingerprint": [12345, 67890],
            "mtime_ms": 1700000100000
          },
          "hubHtml": "<h1>Liquid Glass Viewer</h1>",
          "subpages": [
            {
              "name": "Architecture.md",
              "title": "Architecture",
              "rel_path": "Projects/liquid-glass/Architecture.md",
              "path": "/vault/Projects/liquid-glass/Architecture.md",
              "mtime_ms": 1700000100000,
              "bytes": 4096
            }
          ],
          "agent": {
            "schema_version": 1,
            "preferred_cli": "codex",
            "routing_tags": ["swift", "macos"],
            "workflow_instructions": "Run swift test after edits.",
            "default_cwd": "/Users/demo/Projects/hey-computer",
            "memory_max_chars": 8000
          },
          "memory": {
            "read_only": [],
            "target_file": "/state/projects/liquid-glass/memory.md",
            "target_content": "Zero external SPM dependencies.",
            "target_used_chars": 30,
            "target_max_chars": 8000,
            "combined_used_chars": 30,
            "max_chars": 8000
          },
          "docs": ["spec.md"],
          "threads": [],
          "codingSessions": [
            {
              "id": "cs-1",
              "cli": "claude",
              "conv_id": "conv-abc",
              "project_slug": "liquid-glass",
              "cwd": "/Users/demo/Projects/hey-computer",
              "title": "Build Swift Package",
              "model": "sonnet",
              "owner": "agent",
              "status": "running",
              "tmux_pane": "%4",
              "tmux_window": "@2",
              "handback_requested": false,
              "created_at_ms": 1700000000000,
              "updated_at_ms": 1700000050000,
              "last_summary": "Scaffolding Package.swift",
              "parent_turn_id": 42,
              "target_host": "local"
            }
          ]
        }
        """#

        let detail = try JSONDecoder().decode(ViewerProjectDetail.self, from: Data(json.utf8))
        XCTAssertEqual(detail.id, "liquid-glass")
        XCTAssertTrue(detail.summary.pinned)
        XCTAssertEqual(detail.summary.fingerprint, [12345, 67890])
        XCTAssertEqual(detail.subpages.first?.relPath, "Projects/liquid-glass/Architecture.md")
        XCTAssertEqual(detail.agent.preferredCli, "codex")
        XCTAssertEqual(detail.memory.targetContent, "Zero external SPM dependencies.")
        XCTAssertEqual(detail.codingSessions.count, 1)
        XCTAssertEqual(detail.codingSessions[0].tmuxPane, "%4")
        XCTAssertEqual(detail.codingSessions[0].parentTurnId, 42)
    }

    func testDecodesMemorySnapshotBothCamelCaseAndSnakeCase() throws {
        // CamelCase format from `viewer_core::memory_snapshot_payload`
        let camelJSON = #"""
        {
          "targetFile": "/state/memory.md",
          "targetContent": "Prefers concise answers.",
          "targetUsedChars": 24,
          "targetMaxChars": 12000,
          "combinedUsedChars": 124,
          "maxChars": 12100,
          "readOnly": [
            { "path": "/etc/profile-memory.md", "content": "Base profile", "chars": 100 }
          ]
        }
        """#
        let camel = try JSONDecoder().decode(MemorySnapshot.self, from: Data(camelJSON.utf8))
        XCTAssertEqual(camel.targetFile, "/state/memory.md")
        XCTAssertEqual(camel.targetUsedChars, 24)
        XCTAssertEqual(camel.readOnly.count, 1)
        XCTAssertEqual(camel.readOnly[0].chars, 100)

        // Snake_case format from `src/memory.rs::MemorySnapshot`
        let snakeJSON = #"""
        {
          "read_only": [],
          "target_file": "/state/memory.md",
          "target_content": "Snake case works too.",
          "target_used_chars": 21,
          "target_max_chars": 10000,
          "combined_used_chars": 21,
          "max_chars": 10000
        }
        """#
        let snake = try JSONDecoder().decode(MemorySnapshot.self, from: Data(snakeJSON.utf8))
        XCTAssertEqual(snake.targetContent, "Snake case works too.")
        XCTAssertEqual(snake.maxChars, 10000)
    }

    func testDecodesViewerScheduleDetail() throws {
        let json = #"""
        {
          "summary": {
            "id": 3,
            "name": "morning-brief",
            "title": "Morning Brief",
            "enabled": true,
            "managed": true,
            "running": false,
            "status": "scheduled",
            "mode": "agent",
            "scheduleSpec": "daily 07:30",
            "humanSchedule": "Every day at 07:30",
            "profile": "deep",
            "runCount": 14,
            "consecutiveFailures": 0,
            "nextRunLocal": "Tomorrow 07:30",
            "lastRunLocal": "Today 07:30",
            "lastStatus": "completed",
            "latestTurnId": 42
          },
          "prompt": "Generate morning brief",
          "script": "",
          "noAgent": false,
          "suppressToken": "NO_NEWS",
          "failureDeliver": "notify",
          "maxRuns": 100,
          "recentRuns": [
            {
              "turnId": 42,
              "status": "completed",
              "createdAt": "2026-12-21 07:30",
              "durationMs": 3100,
              "headline": "3 meetings, 2 tasks due",
              "widgetCount": 1
            }
          ],
          "latestTurn": null
        }
        """#

        let detail = try JSONDecoder().decode(ViewerScheduleDetail.self, from: Data(json.utf8))
        XCTAssertEqual(detail.id, 3)
        XCTAssertEqual(detail.summary.name, "morning-brief")
        XCTAssertEqual(detail.summary.runCount, 14)
        XCTAssertEqual(detail.suppressToken, "NO_NEWS")
        XCTAssertEqual(detail.recentRuns.count, 1)
        XCTAssertEqual(detail.recentRuns[0].headline, "3 meetings, 2 tasks due")
    }

    func testBridgeEnvelopeAndIncomingLines() throws {
        let req = BridgeRequestEnvelope.command(
            id: 7,
            type: "history",
            fields: ["query": .string("swift"), "limit": .int(50)]
        )
        let encoded = try JSONEncoder().encode(req)
        let decoded = try JSONDecoder().decode(BridgeRequestEnvelope.self, from: encoded)
        XCTAssertEqual(decoded.id, 7)
        XCTAssertEqual(decoded.cmd["type"]?.stringValue, "history")
        XCTAssertEqual(decoded.cmd["limit"]?.intValue, 50)

        let replyJSON = #"{"id":7,"ok":true,"data":{"daemonConnected":true,"codingSessionsCount":2},"error":null}"#
        let replyLine = try JSONDecoder().decode(BridgeIncomingLine.self, from: Data(replyJSON.utf8))
        guard case .reply(let reply) = replyLine else {
            return XCTFail("Expected .reply")
        }
        XCTAssertEqual(reply.id, 7)
        XCTAssertTrue(reply.ok)
        let status = try XCTUnwrap(reply.data).decode(BridgeStatus.self)
        XCTAssertTrue(status.daemonConnected)
        XCTAssertEqual(status.codingSessionsCount, 2)

        let eventJSON = #"{"event":"stream_chunk","stream_id":"s-42","data":{"delta":"Hello","html":"<p>Hello</p>"}}"#
        let eventLine = try JSONDecoder().decode(BridgeIncomingLine.self, from: Data(eventJSON.utf8))
        guard case .event(let event) = eventLine else {
            return XCTFail("Expected .event")
        }
        XCTAssertEqual(event.event, "stream_chunk")
        XCTAssertEqual(event.streamId, "s-42")
        XCTAssertEqual(event.data?["delta"]?.stringValue, "Hello")

        // Numeric stream_id should also decode cleanly into String
        let numericStreamEventJSON = #"{"event":"stream_progress","stream_id":99,"data":{"status":"Searching"}}"#
        let numericLine = try JSONDecoder().decode(BridgeIncomingLine.self, from: Data(numericStreamEventJSON.utf8))
        guard case .event(let numEv) = numericLine else {
            return XCTFail("Expected .event")
        }
        XCTAssertEqual(numEv.streamId, "99")
    }

    func testDecodesWave2ABridgeBootStatusAndRunCodeFixtures() throws {
        let bootJSON = #"""
        {
          "availableProfiles": ["fast", "deep", "carbon"],
          "profileThinkingLabels": {
            "deep": "Pondering Hard…",
            "carbon": "Diving deep into this rabbit hole..."
          },
          "vaultConfigured": true,
          "skillsDirConfigured": true,
          "stateDirConfigured": true,
          "remarkableAvailable": true,
          "remarkableDir": "/Reading/Morning Brief",
          "todayJournalPath": "Journal/2026-12-21.md",
          "activatedDayPlanDates": ["2026-12-21"],
          "assetsDir": "/opt/hey-computer/assets",
          "startBridgeJs": "(() => {})();",
          "resumeState": {
            "view_mode": "thread",
            "turn_id": 42,
            "scroll_y": 320.0
          },
          "initialView": "thread",
          "projects": [],
          "schedules": []
        }
        """#

        let boot = try JSONDecoder().decode(BootPayload.self, from: Data(bootJSON.utf8))
        XCTAssertEqual(boot.availableProfiles, ["fast", "deep", "carbon"])
        XCTAssertTrue(boot.vaultConfigured)
        XCTAssertTrue(boot.remarkableAvailable)
        XCTAssertEqual(boot.resumeState?.turnId, 42)
        XCTAssertEqual(boot.resumeState?.scrollY, 320.0)
        XCTAssertEqual(boot.assetsDir, "/opt/hey-computer/assets")

        let statusJSON = #"""
        {
          "activeThreads": [
            {
              "turn_id": 55,
              "conversation_id": 50,
              "status": "needs_attention",
              "profile": "deep",
              "title": "Confirm deploy",
              "elapsed_secs": 12.4
            }
          ],
          "queuedThreads": 2,
          "needsAttentionCount": 1,
          "runningSchedules": [3, 8],
          "mcpOauthWarnings": ["linear: token expires soon"],
          "speaking": false,
          "handled": 19
        }
        """#

        let status = try JSONDecoder().decode(BridgeStatus.self, from: Data(statusJSON.utf8))
        XCTAssertTrue(status.daemonConnected)
        XCTAssertEqual(status.activeThreads.count, 1)
        XCTAssertEqual(status.activeThreads[0].elapsedSecs, 12)
        XCTAssertEqual(status.queuedThreads, 2)
        XCTAssertEqual(status.pendingQuestionsCount, 1)
        XCTAssertEqual(status.runningScheduleIds, [3, 8])
        XCTAssertEqual(status.mcpOauthWarnings, ["linear: token expires soon"])
        XCTAssertEqual(status.handled, 19)

        let confirmJSON = #"""
        {
          "needsConfirm": true,
          "denied": false,
          "heading": "Run bash snippet?",
          "preview": "echo hello"
        }
        """#
        let confirm = try JSONDecoder().decode(SnippetConfirmInfo.self, from: Data(confirmJSON.utf8))
        XCTAssertTrue(confirm.needsConfirm)
        XCTAssertFalse(confirm.denied)
        XCTAssertEqual(confirm.heading, "Run bash snippet?")
        XCTAssertEqual(confirm.preview, "echo hello")
    }

    /// The app passes a thread on as it was decoded, and a control needs the `rev`.
    func testACardIsPassedOnWithAllItHas() throws {
        let card = WidgetSpec(
            id: "plan", slot: "a", kind: "day_plan", title: "Day", data: ["a": 1], view: ["state": "active"], rev: "9f2c"
        )
        XCTAssertEqual(try JSONDecoder().decode(WidgetSpec.self, from: JSONEncoder().encode(card)), card)
    }
}
