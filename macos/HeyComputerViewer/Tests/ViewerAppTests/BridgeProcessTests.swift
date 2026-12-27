import Foundation
@testable import HeyComputerViewer
@testable import ViewerShared
import XCTest

/// What the app makes of the bridge as a process: its replies come late, it dies, and
/// the next one counts its streams from 1 again. The bridge is a script here, so that
/// each order of things can be had.
@MainActor
final class BridgeProcessTests: XCTestCase {
    /// As the real one, it drops a request that it is told to let go of before the
    /// daemon has it. A prompt says how long the reply and the beginning take.
    private static let script = #"""
    #!/usr/bin/perl
    use strict; use warnings; use JSON::PP; use Time::HiRes qw(time); use IO::Select;
    $| = 1;
    my $dir = $ENV{HC_FAKE_BRIDGE};
    my $json = JSON::PP->new->canonical;
    my ($stream, $buffer, @later, %waits) = (0, "");
    sub note { open my $f, ">>", "$dir/log"; print $f "@_\n"; close $f }
    sub say_ { print $json->encode($_[0]), "\n" }
    sub later { push @later, [time + $_[0], $_[1]]; @later = sort { $a->[0] <=> $b->[0] } @later }
    sub number {
        my $n = 100;
        if (open my $f, "<", "$dir/turn") { $n = <$f>; close $f }
        open my $f, ">", "$dir/turn"; print $f $n + 1; close $f;
        return $n + 1;
    }
    sub running { open my $f, "<", "$dir/running" or return 0; return <$f> }
    note("process $$");
    sub handle {
        my ($id, $cmd) = ($_[0]{id}, $_[0]{cmd});
        my $type = $cmd->{type};
        my $reply = sub { say_({id => $id, ok => JSON::PP::true, data => $_[0]}) };
        if ($type eq "ask") {
            my ($prompt, $sid) = ($cmd->{prompt}, ++$stream);
            my ($wait) = $prompt =~ /reply (\d+)/; my ($send) = $prompt =~ /send (\d+)/;
            $wait = ($wait // 0) / 1000; $send = ($send // 20) / 1000;
            note("asked $prompt");
            later($wait, sub { $reply->({streamId => $sid, optimisticTurn => {
                id => "stream-$sid", localId => "stream-$sid", conversationId => $cmd->{reply_to}, prompt => $prompt, status => "running",
            }}) });
            $waits{$sid} = $prompt;
            later($wait + $send, sub {
                return unless delete $waits{$sid};
                my $turn = number();
                my %turn = (turnId => $turn, id => $turn, conversationId => $cmd->{reply_to} // $turn, prompt => $prompt, localId => "stream-$sid");
                note("delivered $prompt");
                say_({event => "stream_start", stream_id => $sid, data => {%turn}});
                if ($prompt =~ /hold/) { open my $f, ">", "$dir/running"; print $f $turn; close $f; return }
                later(0.02, sub { say_({event => "stream_done", stream_id => $sid, data => {
                    %turn, markdown => "Yes.", html => "<p>Yes.</p>", widgets => [], statusNotes => [],
                }}) });
            });
        } elsif ($type eq "detach") {
            my $lost = delete $waits{$cmd->{stream_id}};
            note($lost ? "lost $lost" : "detached $cmd->{stream_id}");
            $reply->({});
        } elsif ($type eq "load_thread") {
            my $turn = $cmd->{turn_id};
            my $runs = running() == $turn;
            $reply->({id => "thread-$turn", title => "T", primaryConversationId => $turn, ($runs ? (activeConversationId => $turn) : ()), turns => [{
                id => "$turn", turnId => $turn, conversationId => $turn, prompt => "p",
                ($runs ? (status => "running") : (status => "completed", html => "<p>a</p>", markdown => "a")),
            }]});
        } elsif ($type eq "attach") {
            my ($turn, $sid) = ($cmd->{conversation_id}, ++$stream);
            note("attached $turn");
            $reply->({streamId => $sid});
            my %turn = (turnId => $turn, id => $turn, conversationId => $turn, prompt => "p");
            later(0.02, sub { say_({event => "stream_snapshot", stream_id => $sid, data => {%turn}}) });
            later(0.2, sub {
                unlink "$dir/running";
                say_({event => "stream_done", stream_id => $sid, data => {
                    %turn, markdown => "Yes.", html => "<p>Yes.</p>", widgets => [], statusNotes => [],
                }});
            });
        } else { $reply->({}) }
    }
    my $input = IO::Select->new(\*STDIN);
    while (1) {
        my $wait = @later ? $later[0][0] - time : 5;
        if ($input->can_read($wait > 0 ? $wait : 0)) {
            sysread(STDIN, $buffer, 65536, length $buffer) or exit 0;
            while ($buffer =~ s/^(.*?)\n//) { handle($json->decode($1)) }
        }
        while (@later && $later[0][0] <= time) { (shift @later)->[1]->() }
    }
    """#

    private var folder: URL!
    private var state: AppState!
    private var shown: [(type: String, turn: UInt64?)] = []

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("hc-fake-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let script = folder.appendingPathComponent("bridge")
        try Self.script.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        setenv("HC_FAKE_BRIDGE", folder.path, 1)
        NativeConversation.choose(false)
    }

    override func tearDown() async throws {
        await quit()
        NativeConversation.forget()
        try? FileManager.default.removeItem(at: folder)
    }

    private func launch() async {
        await quit()
        state = AppState(bridge: BridgeClient(binaryOverride: folder.appendingPathComponent("bridge").path))
        shown = []
        state.onCanvasEvent = { [self] type, payload in
            shown.append((type, (payload["turnId"] as? NSNumber)?.uint64Value))
        }
        state.markCanvasReady()
        await state.boot()
    }

    private func quit() async {
        await state?.bridge.stop()
        state = nil
    }

    private var log: [String] {
        (try? String(contentsOf: folder.appendingPathComponent("log"), encoding: .utf8))?.split(separator: "\n").map(String.init) ?? []
    }

    private func until(_ what: String, timeout: TimeInterval = 5, line: UInt = #line, _ isTrue: () -> Bool) async throws {
        let end = Date(timeIntervalSinceNow: timeout)
        while Date.now < end {
            if isTrue() { return }
            try? await Task.sleep(for: .milliseconds(4))
        }
        XCTFail("not in \(timeout) s: \(what)\n\(log.joined(separator: "\n"))", line: line)
        throw CancellationError()
    }

    private func ask(_ text: String) async {
        state.composerText = text
        await state.sendPrompt()
    }

    /// Asks and waits for the end of the answer.
    private func isAnswered(_ text: String, line: UInt = #line) async throws {
        shown = []
        await ask(text)
        try await until("\(text) is answered", line: line) { self.shown.contains { $0.type == "stream_done" } && !self.state.isStreaming }
        XCTAssertNil(state.activeStreamId, line: line)
    }

    // MARK: Another process

    private func kill() throws {
        let last = try XCTUnwrap(log.last { $0.hasPrefix("process ") }?.split(separator: " ").last.flatMap { Int32($0) })
        // Only what this test has started.
        Darwin.kill(last, SIGKILL)
    }

    private var processes: Int { log.count { $0.hasPrefix("process ") } }

    func testAStreamOfTheProcessBeforeIsNotTakenForANewOne() async throws {
        for isNative in [false, true] {
            for way in ["left after", "left before", "asked before it is there", "another thread", "stays"] {
                NativeConversation.choose(isNative)
                await launch()
                await ask("hold it")
                try await until("it streams") { self.state.streamingTurnId != nil }
                let count = processes
                if way == "left before" || way == "asked before it is there" { state.startNewThread() }
                state.status.daemonConnected = true
                try kill()
                if way == "asked before it is there" {
                    // The app has not heard of it yet, or waits to start the next one.
                    try await until("it is known") { !self.state.status.daemonConnected }
                } else {
                    try await until("another one runs") { self.processes > count }
                    try await until("the number is forgotten") { self.state.activeStreamId == nil }
                }
                if way == "left after" { state.startNewThread() }
                if way == "another thread" { await state.selectTurn(7) }
                for index in 1...3 { try await isAnswered("\(way) \(index)") }
            }
        }
    }

    /// The reader closes the prompt after its bridge has died under an answer.
    func testAQuestionAfterAClosedPromptIsNotTakenForTheOneBefore() async throws {
        for isNative in [false, true] {
            for way in ["at once", "before the next one", "after it"] {
                NativeConversation.choose(isNative)
                await launch()
                await ask("hold it")
                try await until("it streams") { self.state.streamingTurnId != nil }
                let count = processes
                state.status.daemonConnected = true
                try kill()
                if way == "before the next one" { try await until("it is known") { !self.state.status.daemonConnected } }
                if way == "after it" {
                    try await until("another one runs") { self.processes > count && self.state.activeStreamId == nil }
                }
                state.leaveThread()
                if way == "at once" {
                    // The dying one can have taken it. Then it is an error, and has an end too.
                    await ask("\(isNative) into the void")
                    try await until("it has an end") { !self.state.isStreaming }
                    try await until("another one runs") { self.processes > count }
                }
                if way == "before the next one" {
                    // The question is what starts it.
                    await ask("\(isNative) starts it, send 200")
                    XCTAssertTrue(state.isStreaming)
                    try await until("it is answered") { !self.state.isStreaming }
                }
                for index in 1...2 { try await isAnswered("\(isNative) \(way) \(index)") }
            }
        }
    }

    func testAnAnswerIsTakenUpAgainByAnotherProcess() async throws {
        for isNative in [false, true] {
            NativeConversation.choose(isNative)
            await launch()
            await ask("hold it")
            try await until("it streams") { self.state.streamingTurnId != nil }
            let turn = try XCTUnwrap(state.streamingTurnId)
            var ends: [(type: String, isAttached: Bool)] = []
            let note = state.onCanvasEvent
            state.onCanvasEvent = { [self] type, payload in
                note?(type, payload)
                if ["stream_done", "stream_error", "stream_attach_ended", "stream_taken"].contains(type) {
                    ends.append((type, log.contains("attached \(turn)")))
                }
            }
            let count = processes
            try kill()
            try await until("another one runs") { self.processes > count && self.state.activeStreamId == nil }
            if !isNative {
                // The page still has the turn as it was, and the composer is free.
                try await Task.sleep(for: .milliseconds(200))
                XCTAssertFalse(state.isStreaming)
                XCTAssertTrue(ends.isEmpty)
                await state.selectTurn(turn)
            }
            // The native view does it by itself.
            try await until("it streams again") { self.state.isStreaming && self.state.streamingTurnId == turn }
            try await until("it is over") { !self.state.isStreaming && !ends.isEmpty }
            XCTAssertEqual(ends.map(\.type), ["stream_done"])
            XCTAssertTrue(ends.allSatisfy(\.isAttached))
            XCTAssertEqual(log.count { $0 == "attached \(turn)" }, 1)
            XCTAssertTrue(state.toasts.isEmpty)
            try await isAnswered("\(isNative) after it")
        }
    }

    func testANewProcessIsAnnouncedBeforeItGetsACommand() async throws {
        let client = BridgeClient(binaryOverride: folder.appendingPathComponent("bridge").path)
        var asked: [Bool] = []
        _ = await client.follow { [self] _ in asked.append(log.contains { $0.hasPrefix("asked") }) }
        let send = Task.detached {
            _ = try await client.send(command: "ask", fields: ["prompt": .string("at once")])
        }
        // The app is busy, and the bridge would have had the time.
        usleep(600_000)
        try await send.value
        XCTAssertEqual(asked, [false])
        await client.stop()
    }

    func testLettingGoOfAStreamDoesNotReachTheNextProcess() async throws {
        let client = BridgeClient(binaryOverride: folder.appendingPathComponent("bridge").path)
        var numbers: [UInt64] = []
        _ = await client.follow { numbers.append($0) }
        _ = try await client.send(command: "ask", fields: ["prompt": .string("hold it")])
        try kill()
        try await until("another one runs") { numbers.count == 2 }
        _ = try await client.send(command: "ask", fields: ["prompt": .string("the next send 300")])
        await client.detach(stream: 1, of: numbers[0])
        try await until("the daemon has it") { self.log.contains("delivered the next send 300") }
        await client.detach(stream: 1, of: numbers[1])
        XCTAssertEqual(log.last, "detached 1")
        await client.stop()
    }

    // MARK: An ask that was left

    func testAnAskIsNotLostWhenItsPageIsLeft() async throws {
        for isNative in [false, true] {
            // Before the reply, and between that and the beginning.
            for (index, times) in [(150, 100), (0, 200)].enumerated() {
                for way in ["new thread", "another thread", "from a card"] {
                    NativeConversation.choose(isNative)
                    await launch()
                    await state.selectTurn(7)
                    let text = "\(isNative) \(way) reply \(times.0) send \(times.1)"
                    let press: Task<Void, Never>
                    if way == "from a card" {
                        await state.selectTurn(8)
                        press = Task { await state.sendPromptText(text, replyTo: 7, page: -1) }
                    } else {
                        press = Task { await self.ask(text) }
                        try await until("it is asked") { self.log.contains("asked \(text)") }
                        if index == 1 { await press.value }
                        if way == "new thread" { state.startNewThread() } else { await state.selectTurn(8) }
                    }
                    await press.value
                    try await until("the daemon has it") { self.log.contains("delivered \(text)") }
                    XCTAssertFalse(log.contains("lost \(text)"))
                    try await until("it is let go of") { self.log.last?.hasPrefix("detached") == true }
                    XCTAssertFalse(state.isStreaming, text)
                    XCTAssertEqual(state.lastTurnId, way == "new thread" ? nil : 8, text)
                    XCTAssertFalse(shown.contains { $0.type == "stream_start" && $0.turn != nil }, text)
                    try await isAnswered("and here")
                }
            }
        }
    }

    func testTwoQuickAsksFromAnEmptyPageBothBegin() async throws {
        await launch()
        await ask("first send 120")
        await ask("second send 20")
        try await until("both have begun") { self.shown.count { $0.type == "stream_start" && $0.turn != nil } == 2 }
    }
}
