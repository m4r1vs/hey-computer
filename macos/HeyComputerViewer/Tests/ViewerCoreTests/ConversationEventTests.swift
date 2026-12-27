import Foundation
import ViewerShared
import XCTest

/// The payloads are written after what `make_stream_event_sink` in `src/viewer_bridge.rs` and
/// `AppState` build.
final class ConversationEventTests: XCTestCase {
    private func event(_ json: String, file: StaticString = #filePath, line: UInt = #line) throws -> ConversationEvent? {
        let payload = try XCTUnwrap(
            JSONDecoder().decode(AnyCodable.self, from: Data(json.utf8)).objectValue,
            file: file,
            line: line
        )
        return ConversationEvent(type: payload["type"]?.stringValue ?? "", payload: payload)
    }

    func testReadsTheStartsOfAnAsk() throws {
        // AppState, from the `optimisticTurn` of the bridge: the id is the local one.
        XCTAssertEqual(
            try event("""
            {"type":"stream_start","optimistic":true,"id":"stream-3","localId":"stream-3","conversationId":57,
             "prompt":"And on Sunday?","hidePrompt":false,"profile":"","badge":"default","projectSlug":null,
             "status":"running","createdAt":"2026-03-02 09:31"}
            """),
            .start(StreamStart(
                localId: "stream-3",
                conversationId: 57,
                prompt: "And on Sunday?",
                profile: "",
                badge: "default",
                createdAt: "2026-03-02 09:31"
            ))
        )
        // The bridge, when the daemon has taken the ask.
        XCTAssertEqual(
            try event("""
            {"type":"stream_start","id":58,"turnId":58,"prompt":"Turn off all Hue room lights.","hidePrompt":true,
             "createdAt":"2026-03-02 09:31","localId":"stream-3","conversationId":57,"profile":"deep","projectSlug":"home"}
            """),
            .start(StreamStart(
                localId: "stream-3",
                turnId: 58,
                conversationId: 57,
                prompt: "Turn off all Hue room lights.",
                hidePrompt: true,
                profile: "deep",
                projectSlug: "home",
                createdAt: "2026-03-02 09:31"
            ))
        )
    }

    func testReadsASnapshot() throws {
        XCTAssertEqual(
            try event("""
            {"type":"stream_snapshot","conversationId":12,"turnId":58,"id":58,"status":"needs_attention",
             "prompt":"And on Sunday?","hidePrompt":false,"profile":null,"projectSlug":null,"markdown":"One at",
             "html":"<p>One at</p>","progress":"Checking the platform",
             "statusNotes":[{"at_ms":1700000001000,"kind":"status","text":"Searching the timetable"}],
             "widgets":[{"id":"departures","kind":"transit_board","title":"Departures","data":{"rows":2}}],
             "pendingQuestion":{"question":"Morning or evening?","kind":"open","asked_at_ms":1700000002000},
             "queuedMessages":[{"at_ms":1700000003000,"from":"user","text":"Also show the prices."}]}
            """),
            .snapshot(StreamSnapshot(
                turnId: 58,
                conversationId: 12,
                status: "needs_attention",
                prompt: "And on Sunday?",
                markdown: "One at",
                html: "<p>One at</p>",
                progress: "Checking the platform",
                statusNotes: [StatusNote(atMs: 1_700_000_001_000, kind: "status", text: "Searching the timetable")],
                widgets: [WidgetSpec(id: "departures", kind: "transit_board", title: "Departures", data: ["rows": 2])],
                pendingQuestion: PendingQuestion(question: "Morning or evening?", askedAtMs: 1_700_000_002_000),
                queuedMessages: [InboxMessage(atMs: 1_700_000_003_000, text: "Also show the prices.")]
            ))
        )
    }

    func testReadsWhatHappensWhileATurnIsLive() throws {
        XCTAssertEqual(
            try event(#"{"type":"stream_progress","id":58,"turnId":58,"status":"Searching the timetable"}"#),
            .progress(turnId: 58, status: "Searching the timetable")
        )
        XCTAssertEqual(
            try event("""
            {"type":"stream_status_note","id":58,"turnId":58,
             "note":{"at_ms":1700000002500,"kind":"question","text":"Shall I book it?","answer":"Yes"}}
            """),
            .statusNote(
                turnId: 58,
                note: StatusNote(atMs: 1_700_000_002_500, kind: "question", text: "Shall I book it?", answer: "Yes")
            )
        )
        XCTAssertEqual(
            try event("""
            {"type":"stream_question","id":58,"turnId":58,"conversationId":12,
             "question":{"question":"Shall I book it?","kind":"yes_no","asked_at_ms":1700000002000}}
            """),
            .question(
                turnId: 58,
                conversationId: 12,
                question: PendingQuestion(question: "Shall I book it?", kind: "yes_no", askedAtMs: 1_700_000_002_000)
            )
        )
        XCTAssertEqual(
            try event(#"{"type":"stream_question_cleared","id":58,"turnId":58,"conversationId":12,"answer":"Yes"}"#),
            .questionCleared(turnId: 58, conversationId: 12, answer: "Yes")
        )
        XCTAssertEqual(
            try event(#"{"type":"stream_chunk","id":58,"turnId":58,"chunk":"One at ","delta":"One at ","html":"<p>One at</p>"}"#),
            .chunk(turnId: 58, delta: "One at ", html: "<p>One at</p>")
        )
        let card = WidgetSpec(id: "departures", kind: "transit_board", title: "Departures", data: ["rows": 2])
        XCTAssertEqual(
            try event("""
            {"type":"stream_widget","id":58,"turnId":58,
             "widget":{"id":"departures","kind":"transit_board","title":"Departures","data":{"rows":2}},
             "widgets":[{"id":"departures","kind":"transit_board","title":"Departures","data":{"rows":2}}]}
            """),
            .widgets(turnId: 58, widgets: [card])
        )
        XCTAssertEqual(try event(#"{"type":"stream_reset","id":58,"turnId":58}"#), .reset(turnId: 58))
    }

    func testReadsAQueuedFollowUpFromTheDaemonAndFromTheApp() throws {
        let message = InboxMessage(atMs: 1_700_000_003_000, from: "user", text: "Also show the prices.")
        // Both look alike, but the app writes the live turn where the daemon writes the conversation.
        XCTAssertEqual(
            try event("""
            {"type":"stream_inbox_queued","conversationId":12,
             "message":{"at_ms":1700000003000,"from":"user","text":"Also show the prices."}}
            """),
            .queued(conversationId: 12, message: message)
        )
        XCTAssertEqual(
            try event("""
            {"type":"stream_inbox_queued","conversationId":58,
             "message":{"at_ms":1700000003000,"from":"user","text":"Also show the prices."}}
            """),
            .queued(conversationId: 58, message: message)
        )
    }

    func testReadsHowATurnEnds() throws {
        XCTAssertEqual(
            try event("""
            {"type":"stream_done","id":58,"turnId":58,"conversationId":12,"prompt":"And on Sunday?","hidePrompt":false,
             "markdown":"One at 10:04.","html":"<p>One at 10:04.</p>","widgets":[],"denied":["curl example.org"],
             "profile":null,"projectSlug":"travel","statusNotes":[],"badge":"default","durationMs":2400,
             "createdAt":"2026-03-02 09:32","activatedDayPlanDates":[]}
            """),
            .done(StreamDone(
                turnId: 58,
                conversationId: 12,
                prompt: "And on Sunday?",
                hidePrompt: false,
                markdown: "One at 10:04.",
                html: "<p>One at 10:04.</p>",
                denied: ["curl example.org"],
                badge: "default",
                projectSlug: "travel",
                durationMs: 2400,
                createdAt: "2026-03-02 09:32"
            ))
        )
        XCTAssertEqual(
            try event(#"{"type":"stream_error","id":58,"turnId":58,"message":"Request cancelled"}"#),
            .failed(localId: nil, turnId: 58, message: "Request cancelled")
        )
        // Before the daemon took the ask there is no turn.
        XCTAssertEqual(
            try event(#"{"type":"stream_error","id":null,"turnId":null,"message":"Computer is not running"}"#),
            .failed(localId: nil, turnId: nil, message: "Computer is not running")
        )
        // AppState, when the bridge refused the ask.
        XCTAssertEqual(
            try event(#"{"type":"stream_error","localId":"local-4","message":"prompt must not be empty"}"#),
            .failed(localId: "local-4", turnId: nil, message: "prompt must not be empty")
        )
        XCTAssertEqual(
            try event(#"{"type":"stream_attach_ended","conversationId":12,"message":"thread #12 is not running"}"#),
            .attachEnded(conversationId: 12)
        )
    }

    /// The words of `src/viewer_bridge.rs`.
    func testReadsWhatBecameOfAStream() throws {
        XCTAssertEqual(
            try event(#"{"type":"stream_error","localId":"stream-4","id":null,"turnId":null,"message":"No"}"#),
            .failed(localId: "stream-4", turnId: nil, message: "No")
        )
        XCTAssertEqual(
            try event(#"{"type":"stream_error","localId":"stream-4","id":58,"turnId":58,"message":"Gone","connectionLost":true}"#),
            .failed(localId: "stream-4", turnId: 58, message: "Gone", connectionLost: true)
        )
        for way in ["answer", "absorbed", "later"] {
            XCTAssertEqual(
                try event(#"{"type":"stream_taken","localId":"stream-4","id":61,"turnId":61,"takenBy":58,"as":"\#(way)"}"#),
                .taken(localId: "stream-4", turnId: 61, by: 58)
            )
        }
        XCTAssertEqual(try event(#"{"type":"bridge_reconnected"}"#), .bridgeStarted)
    }

    func testReadsTheSegmentsOfAnAnswer() throws {
        let read = try event("""
        {"type":"stream_chunk","turnId":58,"delta":"One","html":"<p>One</p>","segments":[
         {"type":"markdown","id":"m0","html":"<p>One</p>","text":"One","first":true,"after":null,"headings":[]},
         {"type":"card","id":"c:departures","widgetId":"departures"},{"type":"later","id":"x"}]}
        """)
        guard case .chunk(_, _, _, let segments?) = read else { return XCTFail("no segments") }
        XCTAssertEqual(segments.count, 2)
        XCTAssertEqual(segments.last, .card(id: "c:departures", widgetID: "departures"))
    }

    func testReadsAThreadAsAppStateSendsIt() throws {
        let thread = ViewerThread(
            id: "thread-12",
            title: "Trains to Hamburg",
            projectSlug: "travel",
            activeConversationId: 12,
            turns: [
                ViewerTurn(
                    id: "12",
                    turnId: 12,
                    conversationId: 12,
                    prompt: "Today?",
                    status: "needs_attention",
                    widgets: [WidgetSpec(id: "departures", kind: "transit_board", title: "Departures")],
                    statusNotes: [StatusNote(atMs: 5, kind: "status", text: "Searching")],
                    pendingQuestion: PendingQuestion(question: "Morning?", askedAtMs: 6)
                ),
            ]
        )
        let payload: [String: AnyCodable] = [
            "thread": try AnyCodable.fromEncodable(thread),
            "activeTurnId": .uint(12),
            "activatedDayPlanDates": .array([]),
        ]
        XCTAssertEqual(ConversationEvent(type: "thread_loaded", payload: payload), .threadLoaded(thread))
        XCTAssertNil(ConversationEvent(type: "thread_loaded", payload: [:]))
    }

    func testAConversationLeavesTheScreen() throws {
        XCTAssertEqual(try event(#"{"type":"clear_canvas","title":"Hey Computer","subtitle":""}"#), .cleared)
        XCTAssertEqual(try event(#"{"type":"markdown_loaded","title":"Notes","filePath":"/tmp/notes.md","html":""}"#), .cleared)
        XCTAssertEqual(try event(#"{"type":"project_hub_loaded","title":"Travel","relPath":"travel.md","html":""}"#), .cleared)
    }

    func testAnIdOfZeroIsNoId() throws {
        XCTAssertEqual(
            try event(#"{"type":"stream_question_cleared","id":0,"turnId":0,"conversationId":0,"answer":""}"#),
            .questionCleared(turnId: nil, conversationId: nil, answer: "")
        )
    }

    func testLeavesOutWhatIsNotAboutTheConversation() throws {
        XCTAssertNil(try event(#"{"type":"theme_changed","theme":"dark"}"#))
        XCTAssertNil(try event(#"{"type":"code_run_started","turnId":58,"lang":"sh"}"#))
        XCTAssertNil(try event(#"{"type":"widget_ack","ok":true}"#))
        // An event that lacks what it is about.
        XCTAssertNil(try event(#"{"type":"stream_status_note","id":58,"turnId":58}"#))
        XCTAssertNil(try event(#"{"type":"stream_question","id":58,"turnId":58,"conversationId":12,"question":null}"#))
        XCTAssertNil(try event(#"{"type":"stream_inbox_queued","conversationId":12}"#))
        XCTAssertNil(try event(#"{"type":"stream_widget","id":58,"turnId":58}"#))
    }
}
