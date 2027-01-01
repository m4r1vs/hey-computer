import AppKit
import Foundation
@testable import HeyComputerViewer
@testable import ViewerConversation
@testable import ViewerShared
import XCTest

/// What the app makes of the bridge as a process: its replies come late, it dies, and
/// the next one counts its streams from 1 again. The bridge is a script here, so that
/// each order of things can be had.
@MainActor
final class BridgeProcessTests: XCTestCase {
    /// As the app does when it starts: a process may be gone when it is written to.
    override class func setUp() {
        super.setUp()
        signal(SIGPIPE, SIG_IGN)
    }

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
    # The threads outlive a process: the turn, its conversation and its prompt.
    sub turns { open my $f, "<", "$dir/turns" or return (); return map { chomp; [split / /, $_, 3] } <$f> }
    sub conversation { my $id = $_[0]; for (turns()) { return $_->[1] if $_->[0] == $id } return $id }
    note("process $$");
    sub handle {
        my ($id, $cmd) = ($_[0]{id}, $_[0]{cmd});
        my $type = $cmd->{type};
        my $reply = sub { say_({id => $id, ok => JSON::PP::true, data => $_[0]}) };
        return $reply->({outcome => "sent", dataBase64 => "QUJD" x 3_500_000}) if $type eq "card_picture";
        if ($type eq "ask") {
            my ($prompt, $sid) = ($cmd->{prompt}, ++$stream);
            my ($wait) = $prompt =~ /reply (\d+)/; my ($send) = $prompt =~ /send (\d+)/;
            my ($last) = $prompt =~ /last (\d+)/;
            $wait = ($wait // 0) / 1000; $send = ($send // 20) / 1000; $last = ($last // ($prompt =~ /early/ ? 100 : 20)) / 1000;
            note("asked $prompt");
            note("to " . ($cmd->{reply_to} // "none") . ($cmd->{interrupt} ? " at once" : "") );
            return say_({id => $id, ok => JSON::PP::false, error => "refused"}) if $prompt =~ /refused/;
            later($wait, sub { $reply->({streamId => $sid, optimisticTurn => {
                id => "stream-$sid", localId => "stream-$sid", conversationId => $cmd->{reply_to}, prompt => $prompt, status => "running",
            }}) });
            $waits{$sid} = $prompt;
            # The daemon can be faster than the reply.
            later($prompt =~ /early/ ? 0 : $wait + $send, sub {
                return unless delete $waits{$sid};
                return say_({event => "stream_error", stream_id => $sid, data => {localId => "stream-$sid", message => "not taken"}})
                    if $prompt =~ /not taken/;
                return say_({event => "stream_error", stream_id => $sid, data => {
                    localId => "stream-$sid", message => "no answer within 10s", connectionLost => JSON::PP::true,
                }}) if $prompt =~ /unheard/;
                my $turn = number();
                my $conversation = $cmd->{reply_to} ? conversation($cmd->{reply_to}) : $turn;
                { open my $f, ">>", "$dir/turns"; print $f "$turn $conversation " . $prompt =~ s/\n.*//sr . "\n"; close $f }
                my %turn = (turnId => $turn, id => $turn, conversationId => $conversation, prompt => $prompt, localId => "stream-$sid");
                note("delivered $prompt");
                # It names the conversation only of a reply.
                say_({event => "stream_start", stream_id => $sid, data => {%turn, ($cmd->{reply_to} ? () : (conversationId => undef))}});
                if ($prompt =~ /hold/) { open my $f, ">", "$dir/running"; print $f $turn; close $f; return }
                later($last, sub { say_({event => "stream_done", stream_id => $sid, data => {
                    %turn, markdown => "Yes.", html => "<p>Yes.</p>", widgets => [], statusNotes => [],
                }}) });
            });
        } elsif ($type eq "queue_prompt") {
            note("queued $cmd->{prompt}");
            return say_({id => $id, ok => JSON::PP::false, error => "refused"}) if $cmd->{prompt} =~ /refused/;
            my $turn = number();
            { open my $f, ">>", "$dir/waiting"; print $f "$turn\n"; close $f }
            $reply->({queued => JSON::PP::true, turnId => $turn});
        } elsif ($type eq "detach") {
            my $lost = delete $waits{$cmd->{stream_id}};
            note($lost ? "lost $lost" : "detached $cmd->{stream_id}");
            $reply->({});
        } elsif ($type eq "cancel_thread") {
            my $id_ = $cmd->{conversation_id};
            note("stopped $id_");
            my $waits_ = 0;
            if (open my $f, "<", "$dir/waiting") { $waits_ = grep { $_ == $id_ } <$f>; close $f }
            # One that was taken in already is not there any more.
            my $answer; $answer = sub {
                return later(0.01, $answer) if -e "$dir/held";
                $reply->({cancelled => JSON::PP::true, cancelledId => $waits_ && !-e "$dir/taken" ? $id_ : undef});
            };
            $answer->();
        } elsif ($type eq "answer_question") {
            note("answered $cmd->{conversation_id} $cmd->{answer}");
            return say_({id => $id, ok => JSON::PP::false, error => "too late"}) if $cmd->{answer} eq "late";
            $reply->({});
        } elsif ($type eq "turn_seen") {
            note("seen $cmd->{turn_id}");
            say_({id => $id, ok => JSON::PP::false, error => "unknown variant"});
        } elsif ($type eq "load_thread") {
            my $turn = $cmd->{turn_id};
            return say_({id => $id, ok => JSON::PP::false, error => "no such turn"}) if $turn == 404;
            return later(0.2, sub { handle({id => $id, cmd => {%$cmd, slow => 1}}) }) if $turn == 405 && !$cmd->{slow};
            my ($runs, $conversation) = (running(), conversation($turn));
            my @turns = grep { $_->[1] == $conversation } turns();
            my @widgets;
            if ($turn == 8 && open my $f, "<", "$dir/card") { @widgets = $json->decode(join "", <$f>); @turns = ([8, 8, "p"], @turns) }
            @turns = ([$turn, $turn, "p"]) unless @turns;
            my $active = grep { $_->[0] == $runs } @turns;
            $reply->({id => "thread-$conversation", title => "T", primaryConversationId => $conversation, ($active ? (activeConversationId => $runs) : ()), turns => [map { {
                id => "$_->[0]", turnId => $_->[0], conversationId => $conversation, prompt => $_->[2],
                ($runs == $_->[0] ? (status => "running") : (status => "completed", html => "<p>Yes.</p>", markdown => "Yes.")),
                ($_->[0] == 8 ? (widgets => \@widgets) : ()),
            } } @turns]});
        } elsif ($type eq "render_markdown_file") {
            $reply->({title => "Knots", filePath => $cmd->{path}, html => "<p>Knots</p>", markdown => "Knots"});
        } elsif ($type eq "attach") {
            my ($turn, $sid) = ($cmd->{conversation_id}, ++$stream);
            note("attached $turn");
            $reply->({streamId => $sid});
            my %turn = (turnId => $turn, id => $turn, conversationId => conversation($turn), prompt => "hold it");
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

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("hc-fake-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let script = folder.appendingPathComponent("bridge")
        try Self.script.write(to: script, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        setenv("HC_FAKE_BRIDGE", folder.path, 1)
    }

    override func tearDown() async throws {
        await quit()
        UserDefaults.standard.removeObject(forKey: "nativeConversationPlace")
        try? FileManager.default.removeItem(at: folder)
    }

    private func launch(isPrompt: Bool = false) async {
        await quit()
        for file in ["turns", "log", "card", "waiting", "taken", "held"] { try? FileManager.default.removeItem(at: folder.appendingPathComponent(file)) }
        state = AppState(bridge: BridgeClient(binaryOverride: folder.appendingPathComponent("bridge").path), isPrompt: isPrompt)
        await state.boot()
    }

    private func quit() async {
        await state?.bridge.stop()
        state = nil
    }

    private var turns: [ConversationTurn] {
        state.conversation.state.items.compactMap { if case .turn(let turn) = $0 { turn } else { nil } }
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
        let page = turns.map { "\($0.turn.turnId ?? 0) \($0.turn.status) \($0.turn.prompt) \(String(describing: $0.stream?.owner))" }
        XCTFail("not in \(timeout) s: \(what)\n\((log + page).joined(separator: "\n"))", line: line)
        throw CancellationError()
    }

    private func ask(_ text: String) async {
        state.composerText = text
        await state.sendPrompt()
    }

    /// Asks and waits for the end of the answer.
    private func isAnswered(_ text: String, line: UInt = #line) async throws {
        await ask(text)
        try await until("\(text) is answered", line: line) {
            self.turns.contains { $0.turn.prompt == text && $0.turn.markdown == "Yes." && $0.stream == nil } && !self.state.isStreaming
        }
        XCTAssertNil(state.page.stream, line: line)
    }

    // MARK: Another process

    private func kill() throws {
        let last = try XCTUnwrap(log.last { $0.hasPrefix("process ") }?.split(separator: " ").last.flatMap { Int32($0) })
        // Only what this test has started.
        Darwin.kill(last, SIGKILL)
    }

    private var processes: Int { log.count { $0.hasPrefix("process ") } }

    /// A photo from the vault is one line of up to 14 MB.
    func testAReplyCanBeOneVeryLongLine() async throws {
        await launch()
        for _ in 0..<2 {
            let reply = try await state.bridge.send(command: "card_picture")
            XCTAssertEqual(reply?["dataBase64"]?.stringValue?.utf8.count, 14_000_000)
        }
    }

    func testAStreamOfTheProcessBeforeIsNotTakenForANewOne() async throws {
        for way in ["left after", "left before", "asked before it is there", "another thread", "stays"] {
            await launch()
            await ask("hold it")
            try await until("it streams") { self.state.runningTurn != nil }
            let count = processes
            if way == "left before" || way == "asked before it is there" { state.closePage() }
            state.status.daemonConnected = true
            try kill()
            if way == "asked before it is there" {
                // The app has not heard of it yet, or waits to start the next one.
                try await until("it is known") { !self.state.status.daemonConnected }
            } else {
                try await until("another one runs") { self.processes > count }
                try await until("the number is forgotten") { self.state.page.stream == nil }
            }
            if way == "left after" { state.closePage() }
            if way == "another thread" { await state.selectTurn(7) }
            for index in 1...3 { try await isAnswered("\(way) \(index)") }
        }
    }

    /// The reader closes the prompt after its bridge has died under an answer.
    func testAQuestionAfterAClosedPromptIsNotTakenForTheOneBefore() async throws {
        for way in ["at once", "before the next one", "after it"] {
            await launch()
            await ask("hold it")
            try await until("it streams") { self.state.runningTurn != nil }
            let count = processes
            state.status.daemonConnected = true
            try kill()
            if way == "before the next one" { try await until("it is known") { !self.state.status.daemonConnected } }
            if way == "after it" {
                try await until("another one runs") { self.processes > count && self.state.page.stream == nil }
            }
            state.leaveThread()
            if way == "at once" {
                // The dying one can have taken it. Then it is an error, and has an end too.
                await ask("into the void")
                try await until("it has an end") { !self.state.isStreaming }
                try await until("another one runs") { self.processes > count }
            }
            if way == "before the next one" {
                // The question is what starts it.
                await ask("starts it, send 200")
                XCTAssertTrue(state.isStreaming)
                try await until("it is answered") { !self.state.isStreaming }
            }
            for index in 1...2 { try await isAnswered("\(way) \(index)") }
        }
    }

    func testAnAnswerIsTakenUpAgainByAnotherProcess() async throws {
        await launch()
        await ask("hold it")
        try await until("it streams") { self.state.runningTurn != nil }
        let turn = try XCTUnwrap(state.runningTurn)
        let count = processes
        try kill()
        try await until("another one runs") { self.processes > count && self.state.page.stream == nil }
        // By itself, and not before that is an end of it to be seen.
        try await until("it is attached to") {
            guard !self.log.contains("attached \(turn)") else { return true }
            XCTAssertEqual(self.turns.map(\.turn.status), ["running"])
            return false
        }
        try await until("it streams again") { self.state.isStreaming && self.state.runningTurn == turn }
        try await until("it is over") { !self.state.isStreaming }
        XCTAssertEqual(turns.map(\.turn.status), ["completed"])
        XCTAssertEqual(turns.map(\.turn.markdown), ["Yes."])
        XCTAssertEqual(log.count { $0 == "attached \(turn)" }, 1)
        XCTAssertTrue(state.toasts.isEmpty)
        try await isAnswered("after it")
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
        // Before the reply, and between that and the beginning.
        for (index, times) in [(150, 100), (0, 200)].enumerated() {
            for way in ["new thread", "another thread"] {
                await launch()
                await state.selectTurn(7)
                let text = "\(way) reply \(times.0) send \(times.1)"
                let press = Task { await self.ask(text) }
                try await until("it is asked") { self.log.contains("asked \(text)") }
                if index == 1 { await press.value }
                if way == "new thread" { state.closePage() } else { await state.selectTurn(8) }
                await press.value
                try await until("the daemon has it") { self.log.contains("delivered \(text)") }
                XCTAssertFalse(log.contains("lost \(text)"))
                try await until("it is let go of") { self.log.last?.hasPrefix("detached") == true }
                XCTAssertFalse(state.isStreaming, text)
                XCTAssertEqual(state.lastTurnId, way == "new thread" ? nil : 8, text)
                XCTAssertFalse(turns.contains { $0.turn.prompt == text }, text)
                try await isAnswered("and here")
            }
        }
    }

    // MARK: Only to the conversation on screen

    private var sent: [String] { log.filter { $0.hasPrefix("to ") } }
    private var numbers: [UInt64?] { turns.map(\.turn.turnId) }

    /// `--ask --reply-to 7 --steer`, in both orders of the reply and the beginning.
    func testAPromptForAConversationOpensItFirst() async throws {
        for text in ["now", "early reply 60"] {
            await launch(isPrompt: true)
            state.setAskContext(AskContext(replyTo: 7, steer: true))
            try await isAnswered(text)
            XCTAssertEqual(turns.map(\.turn.prompt), ["p", text])
            XCTAssertEqual(sent.last, "to 7 at once")
            // And so does what is asked after it.
            let turn = try XCTUnwrap(state.lastTurnId)
            try await isAnswered("and here")
            XCTAssertEqual(sent.last, "to \(turn)")
            XCTAssertEqual(turns.count, 3)
        }
    }

    /// From a notification, while the window shows another thread or none.
    func testAReplyFromElsewhereOpensItsConversation() async throws {
        for before in [nil, 8] as [UInt64?] {
            for text in ["now", "early reply 60"] {
                await launch()
                if let before { await state.selectTurn(before) }
                await state.sendPromptText(text, to: .turn(7))
                try await until("it is answered") { self.turns.last?.turn.markdown == "Yes." && self.turns.count == 2 && !self.state.isStreaming }
                XCTAssertEqual(turns.map(\.turn.prompt), ["p", text])
                XCTAssertEqual(sent, ["to 7"])
                XCTAssertEqual(state.selectedTurnId, state.lastTurnId)
                try await isAnswered("and here")
                XCTAssertEqual(turns.count, 3)
            }
        }
    }

    func testWhatCannotBeAskedThereStaysInTheComposer() async throws {
        // The prompt still knows what it is for.
        await launch(isPrompt: true)
        let file = try XCTUnwrap(ComposerAttachment(fileURL: folder.appendingPathComponent("bridge")))
        state.setAskContext(AskContext(replyTo: 404, steer: true, hint: "h"), attachments: [file])
        await ask("lost")
        XCTAssertEqual(state.composerText, "lost")
        XCTAssertEqual(state.attachments.map(\.path), [file.path])
        XCTAssertEqual(state.askContext?.replyTo, 404)
        XCTAssertEqual(state.composerHint, "h")
        XCTAssertFalse(state.isStreaming)
        XCTAssertFalse(state.toasts.isEmpty)
        XCTAssertEqual(sent, [])

        // A notification, over another thread. What was typed there stays too.
        await launch()
        await state.selectTurn(8)
        state.composerText = "typed"
        await state.sendPromptText("lost", to: .turn(404))
        XCTAssertEqual(state.composerText, "lost\n\ntyped")
        XCTAssertEqual(numbers, [8])
        XCTAssertEqual(state.lastTurnId, 8)
        XCTAssertEqual(sent, [])

        // A thread that is being opened when the reader sends something.
        for way in ["shown", "left", "closed"] {
            await launch(isPrompt: way == "closed")
            let open = Task { await self.state.selectTurn(405) }
            try await until("it is loading") { self.state.isLoading }
            state.composerText = "meanwhile"
            let press = Task { await self.state.sendPrompt() }
            try await until("it was sent off") { self.state.composerText.isEmpty }
            if way == "left" { await state.selectTurn(8) }
            if way == "closed" { state.leaveThread() }
            await press.value
            await open.value
            XCTAssertEqual(sent, way == "shown" ? ["to 405"] : [], way)
            XCTAssertEqual(state.composerText, way == "shown" ? "" : "meanwhile", way)
        }
    }

    func testMessagesKeepTheirOrder() async throws {
        for _ in 1...4 {
            await launch()
            let open = Task { await self.state.selectTurn(405) }
            try await until("it is loading") { self.state.isLoading }
            var presses: [Task<Void, Never>] = []
            for text in ["first reply 60", "second", "third"] {
                state.composerText = text
                presses.append(Task { await self.state.sendPrompt() })
                try await until("it was sent off") { self.state.composerText.isEmpty }
            }
            for press in presses { await press.value }
            await open.value
            XCTAssertEqual(log.filter { $0.hasPrefix("asked") }, ["asked first reply 60", "asked second", "asked third"])
            try await until("all are answered") { self.turns.filter { $0.turn.markdown == "Yes." }.count == 4 && !self.state.isStreaming }
            XCTAssertEqual(turns.map(\.turn.prompt), ["p", "first reply 60", "second", "third"])
        }
    }

    func testAnotherPromptHasNothingOfTheOneBefore() async throws {
        await launch(isPrompt: true)
        state.setAskContext(AskContext(replyTo: 406))
        try await isAnswered("about boats")
        XCTAssertEqual(sent, ["to 406"])
        state.leaveThread()
        try await isAnswered("something else")
        XCTAssertEqual(sent.last, "to none")

        // Nor of one whose thread is still loaded. This is what the controller goes by.
        state.leaveThread()
        XCTAssertFalse(state.hasThread)
        let open = Task { await self.state.selectTurn(405) }
        try await until("it is loading") { self.state.isLoading }
        XCTAssertTrue(state.hasThread)
        state.leaveThread()
        try await isAnswered("yet another")
        await open.value
        XCTAssertEqual(sent.last, "to none")
        XCTAssertEqual(turns.count, 1)
    }

    /// The answer goes on while a document is read, and what is asked there begins a conversation.
    func testADocumentIsNotPartOfTheThreadBefore() async throws {
        await launch()
        await ask("slow send 150")
        await state.openMarkdownFile("/tmp/knots.md")
        XCTAssertFalse(state.isStreaming)
        try await until("it has begun and ended") { self.log.contains("delivered slow send 150") }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNotNil(state.conversation.state.document)
        XCTAssertNil(state.lastTurnId)
        XCTAssertNil(state.selectedTurnId)
        XCTAssertNil(state.runningTurn)
        try await isAnswered("of the document")
        XCTAssertEqual(sent, ["to none", "to none"])
        XCTAssertEqual(turns.count, 1)

        // While it streams.
        await ask("hold it")
        try await until("it streams") { self.state.runningTurn != nil }
        await state.openMarkdownFile("/tmp/knots.md")
        XCTAssertNil(state.runningTurn)
        XCTAssertNil(state.page.conversation)
        try await isAnswered("of the document again")
        XCTAssertEqual(sent.last, "to none")
    }

    func testEventsOfATurnThatIsNotShownDoNotMoveTheComposer() async throws {
        await launch()
        await state.selectTurn(8)
        // In doubt whose they are, as when an ask waits for its reply.
        let press = Task { await self.ask("mine reply 150") }
        try await until("it is asked") { self.log.contains("asked mine reply 150") }
        for event in ["stream_start", "stream_snapshot", "stream_done"] {
            state.handleBridgeEvent(BridgeEvent(event: event, streamId: "77", data: ["turnId": 900, "id": 900, "conversationId": 900]))
            XCTAssertEqual(state.lastTurnId, 8, event)
            XCTAssertEqual(state.selectedTurnId, 8, event)
            XCTAssertNil(state.runningTurn, event)
            XCTAssertTrue(state.isStreaming, event)
        }
        await press.value
        try await until("mine is answered") { self.turns.last?.turn.markdown == "Yes." && !self.state.isStreaming }
        XCTAssertEqual(turns.count, 2)

        // One that is shown ends while the next one is written.
        await ask("hold it")
        try await until("it streams") { self.state.runningTurn != nil }
        let running = state.runningTurn
        state.handleBridgeEvent(BridgeEvent(event: "stream_done", streamId: "77", data: ["turnId": 8, "id": 8, "conversationId": 8]))
        XCTAssertTrue(state.isStreaming)
        XCTAssertEqual(state.runningTurn, running)
    }

    /// The daemon goes on with the last conversation, which the prompt does not show, and its turn runs.
    func testAnAskThatARunningTurnTookOpensThatTurn() async throws {
        await launch(isPrompt: true)
        await ask("reply 0 send 5000")
        let stream = try XCTUnwrap(state.page.stream)
        state.handleBridgeEvent(BridgeEvent(event: "stream_taken", streamId: stream, data: [
            "localId": .string("stream-\(stream)"), "id": 61, "turnId": 61, "takenBy": 7, "as": "absorbed",
        ]))
        try await until("the turn is there") { self.numbers == [7] }
        XCTAssertEqual(state.lastTurnId, 7)
        XCTAssertTrue(state.hasThread)
    }

    private func send(_ text: String, to turn: UInt64) -> Task<Void, Never> {
        Task { await self.state.sendPromptText(text, to: .turn(turn)) }
    }

    private func press(_ text: String) async throws -> Task<Void, Never> {
        state.composerText = text
        let press = Task { await self.state.sendPrompt() }
        try await until("it was sent off") { self.state.composerText.isEmpty }
        return press
    }

    func testTheFirstOfTwoTurnsRunsOnWhenTheSecondEnds() async throws {
        await launch()
        await ask("first last 400")
        await ask("second")
        try await until("the second is answered") { self.turns.last?.turn.prompt == "second" && self.turns.last?.turn.markdown == "Yes." }
        let first = try XCTUnwrap(turns.first?.turn.turnId)
        XCTAssertEqual(turns.first?.turn.markdown, "")
        XCTAssertTrue(state.isStreaming)
        XCTAssertEqual(state.runningTurn, first)
        // Nor does a stream that ends without its turn hide it.
        state.handleBridgeEvent(BridgeEvent(event: "stream_attach_ended", streamId: "77", data: [:]))
        XCTAssertTrue(state.isStreaming)
        await state.cancelActiveStream()
        XCTAssertTrue(log.contains("stopped \(first)"))
        try await until("the first is too") { !self.state.isStreaming }
        XCTAssertEqual(turns.map(\.turn.markdown), ["Yes.", "Yes."])
    }

    /// The bridge has both at once, and is slower with the first.
    func testAMessageWaitsUntilTheDaemonHasTheOneBefore() async throws {
        await launch()
        await ask("one send 200")
        await ask("two")
        try await until("both are answered") { self.turns.filter { $0.turn.markdown == "Yes." }.count == 2 && !self.state.isStreaming }
        XCTAssertEqual(log.filter { $0.hasPrefix("delivered") }, ["delivered one send 200", "delivered two"])
        XCTAssertEqual(sent, try ["to none", "to \(XCTUnwrap(turns.first?.turn.turnId))"])
    }

    func testStopIsForAllThatWasSentBeforeIt() async throws {
        // Also when the bridge has not named the first yet.
        for (way, text) in ["stays", "opened again", "another"].flatMap({ way in ["one send 200", "one reply 150"].map { (way, $0) } }) {
            await launch()
            await state.selectTurn(8)
            let first = try await press(text)
            try await until("it is asked") { self.log.contains("asked \(text)") }
            let second = try await press("two")
            await state.cancelActiveStream()
            if way != "stays" { await state.selectTurn(way == "another" ? 9 : 8) }
            await first.value
            await second.value
            XCTAssertEqual(state.composerText, "two", way)
            try await until("the first is stopped") { self.log.contains { $0.hasPrefix("stopped") } }
            let begun = try String(contentsOf: folder.appendingPathComponent("turn"), encoding: .utf8)
            XCTAssertEqual(log.filter { $0.hasPrefix("stopped") }, ["stopped \(begun)"], way)
            XCTAssertEqual(sent, ["to 8"], way)
            try await until("it is over") { !self.state.isStreaming }
            // What comes after it is not.
            try await isAnswered("three")
        }
    }

    func testAWaitingMessageDoesNotTurnThePageBack() async throws {
        for isPrompt in [true, false] {
            await launch(isPrompt: isPrompt)
            await ask("one send 200")
            let reply = send("two", to: 7)
            try await until("it is there") { self.state.lastTurnId == 7 && !self.state.isLoading }
            if isPrompt { state.leaveThread() } else { await state.selectTurn(9) }
            await reply.value
            XCTAssertEqual(numbers, isPrompt ? [] : [9])
            XCTAssertEqual(sent, ["to none"])
            XCTAssertEqual(state.composerText, "two")
        }
    }

    func testWhatTheDaemonDoesNotTakeIsThereToBeSentAgain() async throws {
        for text in ["refused", "not taken", "lost send 3000"] {
            for isLeft in [false, true] where text != "refused" || !isLeft {
                await launch()
                await state.selectTurn(8)
                let file = try XCTUnwrap(ComposerAttachment(fileURL: folder.appendingPathComponent("bridge")))
                state.attachments = [file]
                await ask(text)
                if isLeft { await state.selectTurn(9) }
                if text.hasPrefix("lost") { try kill() }
                try await until("\(text) is there again") { self.state.composerText == text }
                XCTAssertEqual(state.attachments.map(\.path), [file.path], text)
                XCTAssertFalse(state.isStreaming, text)
                state.attachments = []
                try await isAnswered("and here")
            }
        }
    }

    // MARK: The composer and what waits

    /// A conversation with a turn that goes on, and "Later" waiting behind it.
    private func queueOne() async throws -> InboxMessage {
        await launch()
        await ask("hold it")
        try await until("it streams") { self.state.runningTurn != nil }
        state.composerText = "Later"
        await state.submit()
        let running = try XCTUnwrap(state.page.stream)
        // The daemon says it on the stream of the turn, without the number that it waits as.
        state.handleBridgeEvent(BridgeEvent(event: "stream_inbox_queued", streamId: running, data: [
            "conversationId": .uint(1), "message": ["text": "Later", "from": "user", "at_ms": 5],
        ]))
        let message = try XCTUnwrap(turns.first?.queued.first)
        XCTAssertEqual(turns.first?.queued.count, 1)
        XCTAssertNotNil(message.turnId)
        XCTAssertEqual(state.composerText, "")
        return message
    }

    func testAMessageThatWaitsCanBeTakenBack() async throws {
        let message = try await queueOne(), turn = try XCTUnwrap(message.turnId)
        await state.act(.remove, on: message)
        XCTAssertEqual(turns.first?.queued, [])
        XCTAssertEqual(log.filter { $0.hasPrefix("stopped") }, ["stopped \(turn)"])
        XCTAssertEqual(state.composerText, "")
        XCTAssertTrue(state.isStreaming, "the answer goes on")
        XCTAssertEqual(state.toasts, [])
        // The daemon may still list it when it is attached to again.
        state.handleBridgeEvent(BridgeEvent(event: "stream_inbox_queued", streamId: state.page.stream, data: [
            "conversationId": .uint(1), "message": ["text": "Later", "from": "user", "at_ms": 6],
        ]))
        XCTAssertEqual(turns.first?.queued, [])
    }

    func testANudgeSendsWhatWaitsAtOnce() async throws {
        let message = try await queueOne()
        await state.act(.nudge, on: message)
        XCTAssertEqual(turns.first?.queued, [])
        try await until("it is asked") { self.sent.count == 2 }
        XCTAssertTrue(log.contains("asked Later"))
        XCTAssertTrue(try XCTUnwrap(sent.last).hasSuffix(" at once"), "\(sent)")
    }

    /// The daemon takes all that is sent then as the answer.
    func testANudgeIsNotTheAnswerToAQuestion() async throws {
        func ask() {
            state.handleBridgeEvent(BridgeEvent(event: "stream_question", streamId: state.page.stream, data: [
                "turnId": .uint(turns[0].turn.turnId ?? 0), "question": ["question": "Which one?", "kind": "text", "asked_at_ms": 1],
            ]))
        }
        var message = try await queueOne()
        ask()
        XCTAssertTrue(state.isAwaitingAnswer)
        await state.act(.nudge, on: message)
        XCTAssertEqual(turns.first?.queued.count, 1, "it goes on waiting")
        XCTAssertEqual(log.filter { $0.hasPrefix("stopped") }, [])
        try await until("it says so") { self.state.toasts.map(\.message) == [self.state.copy.composer.notNudged] }

        // It comes while the message is taken back.
        message = try await queueOne()
        let held = folder.appendingPathComponent("held")
        try Data().write(to: held)
        let nudge = Task { await state.act(.nudge, on: message) }
        try await until("it is taken back") { self.log.contains { $0.hasPrefix("stopped") } }
        ask()
        try FileManager.default.removeItem(at: held)
        await nudge.value
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(state.composerText, "Later", "it is there to be sent again")
        try await until("it says so") { self.state.toasts.map(\.message) == [self.state.copy.composer.notNudged] }
    }

    func testWhatWasTakenInAlreadyIsNotSentTwice() async throws {
        for action in [QueueAction.nudge, .remove] {
            let message = try await queueOne()
            try Data().write(to: folder.appendingPathComponent("taken"))
            await state.act(action, on: message)
            XCTAssertEqual(sent.count, 1)
            XCTAssertEqual(turns.first?.queued.count, 1)
            try await until("it says so") { !self.state.toasts.isEmpty }
        }
    }

    func testTheComposerAnswersAQuestion() async throws {
        try await openACard()
        var turn = try XCTUnwrap(turns.first?.turn)
        (turn.status, turn.pendingQuestion) = ("needs_attention", PendingQuestion(question: "Which one?"))
        state.conversation.receive(.threadLoaded(ViewerThread(id: "thread-8", title: "T", turns: [turn])), stream: nil)
        state.composerText = "The blue one"
        await state.submit()
        XCTAssertEqual(log.filter { $0.hasPrefix("answered") }, ["answered 8 The blue one"])
        XCTAssertEqual(state.composerText, "")
        XCTAssertEqual(sent, [])
        state.composerText = "late"
        await state.submit()
        XCTAssertEqual(state.composerText, "late", "it is there to be sent again")
    }

    func testTheDigitsPressTheAnswers() async throws {
        try await openACard()
        func press(_ key: String, _ flags: NSEvent.ModifierFlags = [], isTyping: Bool = false) throws -> Bool {
            let event = try XCTUnwrap(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0, context: nil,
                characters: key, charactersIgnoringModifiers: key, isARepeat: false, keyCode: 18
            ))
            return state.answers(with: event, isTyping: isTyping)
        }
        XCTAssertFalse(try press("1"), "nothing is asked")
        var turn = try XCTUnwrap(turns.first?.turn)
        (turn.status, turn.pendingQuestion) = ("needs_attention", PendingQuestion(question: "Which one?", kind: "choice", options: ["Red", "Blue"]))
        state.conversation.receive(.threadLoaded(ViewerThread(id: "thread-8", title: "T", turns: [turn])), stream: nil)
        XCTAssertFalse(try press("3"))
        XCTAssertFalse(try press("2", isTyping: true), "it is a part of the answer")
        XCTAssertTrue(try press("1"))
        try await until("the first is sent") { self.log.last == "answered 8 Red" }
        XCTAssertTrue(try press("2", .option, isTyping: true))
        try await until("the second is sent") { self.log.last == "answered 8 Blue" }
    }

    func testAnAnswerIsSeenOnlyByAReader() async throws {
        await launch()
        func seen() -> [String] { log.filter { $0.hasPrefix("seen") } }
        try await isAnswered("one")
        XCTAssertEqual(seen(), [])
        state.isInFront = { true }
        try await isAnswered("two")
        let turn = try XCTUnwrap(state.lastTurnId)
        try await until("it is seen") { seen().last == "seen \(turn)" }
        await state.selectTurn(8)
        try await until("the other one too") { seen().last == "seen 8" }
        // An older daemon does not know of it, which is not the reader's to hear.
        XCTAssertEqual(state.toasts, [])
    }

    // MARK: Changes on a card

    /// Turn 8 with a card, on which the bread is ticked.
    private func openACard() async throws {
        await launch()
        let card: AnyCodable = ["id": "plan", "kind": "a", "title": "Day", "rev": "r", "view": [
            "title": "Day", "state": "active", "children": [["type": "item", "name": "a", "title": "Bake bread", "checked": false]],
        ]]
        try JSONEncoder().encode(card).write(to: folder.appendingPathComponent("card"))
        await state.selectTurn(8)
        try tick(true)
        XCTAssertEqual(state.cardChanges, ["✓ Bake bread"])
    }

    private func tick(_ isOn: Bool) throws {
        let card = try XCTUnwrap(turns.first?.turn.widgets.first?.card)
        state.conversation.cards.inputs.input(of: CardKey(turn: .id(8), card: "plan")).set(.tick(isOn), of: card.children[0], in: card)
    }

    private static let below = "\n\nChanges on the card:\n✓ Bake bread"

    func testChangesGoAlongWithATypedMessage() async throws {
        for interrupt in [false, true] {
            try await openACard()
            // Alone they are nothing to send.
            state.composerText = " "
            await state.sendPrompt(interrupt: interrupt)
            await state.queuePrompt()
            XCTAssertEqual(sent, [])
            state.composerText = "Hello"
            await state.sendPrompt(interrupt: interrupt)
            XCTAssertEqual(turns.last?.turn.prompt, "Hello" + Self.below)
            XCTAssertEqual(state.cardChanges, [])
            try await until("it is answered") { !self.state.isStreaming }
            try await isAnswered("And now")
        }
    }

    func testChangesGoAlongWithAFollowUpThatIsQueued() async throws {
        for text in ["Later", "refused"] {
            try await openACard()
            await ask("hold it")
            try await until("it streams") { self.state.runningTurn != nil }
            try tick(false)
            XCTAssertEqual(state.cardChanges, ["✗ Bake bread"])
            state.composerText = text
            await state.queuePrompt()
            XCTAssertTrue(log.contains("queued \(text)"))
            XCTAssertTrue(log.contains("✗ Bake bread"), "\(log)")
            XCTAssertEqual(state.composerText, text == "refused" ? text : "")
            XCTAssertEqual(state.cardChanges, text == "refused" ? ["✗ Bake bread"] : [])
        }
    }

    func testChangesOfAMessageThatIsNotTakenAreNotLost() async throws {
        for text in ["refused", "not taken"] {
            try await openACard()
            await ask(text)
            try await until("\(text) is there again") { self.state.composerText == text }
            XCTAssertTrue(log.contains("asked \(text)") && log.contains("✓ Bake bread"), text)
            XCTAssertEqual(state.cardChanges, ["✓ Bake bread"], text)
        }
        // Another conversation is open by then. They stay with their own.
        try await openACard()
        await ask("not taken send 200")
        await state.selectTurn(9)
        try await until("it is there again") { self.state.composerText == "not taken send 200" }
        XCTAssertEqual(state.cardChanges, [])
        try await isAnswered("and here")
    }

    func testAnAnswerToAQuestionSaysNothingOfTheCard() async throws {
        try await openACard()
        await ask("hold it\n✓ Bake bread")
        try await until("it streams") { self.state.runningTurn != nil }
        try tick(false)
        let stream = try XCTUnwrap(state.page.stream)
        state.handleBridgeEvent(BridgeEvent(event: "stream_question", streamId: stream, data: [
            "turnId": .uint(try XCTUnwrap(state.runningTurn)), "question": ["question": "Which one?"],
        ]))
        XCTAssertTrue(state.isAwaitingAnswer)
        XCTAssertEqual(state.cardChanges, [])
        state.composerText = "The first"
        await state.queuePrompt()
        XCTAssertTrue(log.contains("queued The first"))
        // An answer that does not arrive is one again when it is sent again.
        for _ in 1...2 {
            state.composerText = "not taken"
            await state.sendPrompt()
            try await until("it is there again") { self.state.composerText == "not taken" }
            try await Task.sleep(for: .milliseconds(50))
            XCTAssertTrue(state.isAwaitingAnswer)
            XCTAssertFalse(state.isWorking)
            XCTAssertEqual(state.cardChanges, [])
        }
        XCTAssertEqual(log.count { $0 == "asked not taken" }, 2)
        XCTAssertFalse(log.contains("Changes on the card:"))
        state.handleBridgeEvent(BridgeEvent(event: "stream_question_cleared", streamId: stream, data: [
            "turnId": .uint(try XCTUnwrap(state.runningTurn)), "answer": "The first",
        ]))
        XCTAssertFalse(state.isAwaitingAnswer)
        XCTAssertTrue(state.isWorking)
        XCTAssertEqual(state.cardChanges, ["✗ Bake bread"])
    }

    /// Before any stream tells of it.
    func testAThreadThatIsOpenedWithItsQuestionWaitsForAnAnswer() async throws {
        try await openACard()
        var turn = try XCTUnwrap(turns.first?.turn)
        (turn.status, turn.pendingQuestion) = ("needs_attention", PendingQuestion(question: "Which one?"))
        state.conversation.receive(.threadLoaded(ViewerThread(id: "thread-8", title: "T", turns: [turn])), stream: nil)
        XCTAssertTrue(state.isAwaitingAnswer)
        XCTAssertEqual(state.cardChanges, [])
        state.closePage()
        XCTAssertFalse(state.isAwaitingAnswer)
    }

    func testNoChangesGoToAnotherConversation() async throws {
        // While the other one is loaded, the card is still on screen.
        try await openACard()
        let open = Task { await state.selectTurn(405) }
        try await until("it is loading") { self.state.isLoading }
        XCTAssertEqual(state.cardChanges, [])
        await ask("over there")
        await open.value
        try await until("it is answered") { !self.state.isStreaming }
        XCTAssertEqual(turns.last?.turn.prompt, "over there")
        XCTAssertEqual(numbers.first, 405)

        try await openACard()
        state.closePage()
        XCTAssertEqual(state.cardChanges, [])
        try await isAnswered("something new")
        XCTAssertFalse(log.contains("Changes on the card:"))
    }

    func testAStreamThatEndsBeforeItsReplyIsOver() async throws {
        for text in ["early last 10 reply 150", "early not taken reply 150"] {
            await launch()
            await state.selectTurn(8)
            await ask(text)
            XCTAssertFalse(state.isStreaming, text)
            XCTAssertEqual(turns.map(\.turn.status), ["completed", text.contains("not") ? "failed" : "completed"])
            XCTAssertEqual(state.composerText, text.contains("not") ? text : "")
            try await isAnswered("and here")
        }
    }

    /// The daemon sends no notification of a turn that somebody still watches.
    func testEveryTurnOfAPageIsLetGoOf() async throws {
        for isPrompt in [true, false] {
            await launch(isPrompt: isPrompt)
            await ask("first last 3000")
            await ask("second last 3000")
            try await until("both run") { self.log.count { $0.hasPrefix("delivered") } == 2 && self.state.conversation.runningTurns.count == 2 }
            if isPrompt { state.leaveThread() } else { await state.selectTurn(9) }
            try await until("nobody watches") { ["detached 1", "detached 2"].allSatisfy(self.log.contains) }
        }
    }

    func testAMessageThatMayHaveArrivedComesBackWithAWord() async throws {
        let sentence = state?.copy.fail.mayHaveArrived ?? SharedCopy.fallback.fail.mayHaveArrived
        for (text, isUnsure) in [("unheard", true), ("lost send 3000", true), ("not taken", false)] {
            for isLeft in [false, true] {
                await launch()
                await state.selectTurn(8)
                await ask(text)
                if isLeft { await state.selectTurn(9) }
                if text.hasPrefix("lost") { try kill() }
                try await until("\(text) is there again") { self.state.composerText == text && !self.state.toasts.isEmpty }
                try await Task.sleep(for: .milliseconds(50))
                XCTAssertEqual(state.toasts.contains { $0.message == sentence }, isUnsure, text)
                if isUnsure { XCTAssertEqual(state.toasts.count, 1, text) }
                XCTAssertFalse(state.isStreaming, text)
                if !isLeft { XCTAssertEqual(turns.last?.turn.status, "failed", text) }
            }
        }
    }

    func testMessagesComeBackInTheirOrder() async throws {
        await launch()
        await ask("one send 200")
        var files: [ComposerAttachment] = []
        var presses: [Task<Void, Never>] = []
        for name in ["two", "three", "four"] {
            let url = folder.appendingPathComponent(name)
            try Data(name.utf8).write(to: url)
            try files.append(XCTUnwrap(ComposerAttachment(fileURL: url)))
            state.attachments = [files.last!]
            try await presses.append(press(name))
        }
        state.composerText = "typed"
        await state.cancelActiveStream()
        for press in presses { await press.value }
        XCTAssertEqual(state.composerText, "two\n\nthree\n\nfour\n\ntyped")
        XCTAssertEqual(state.attachments, files)
        // What is sent and comes back again is not taken for what is still there.
        try await until("the first is over") { !self.state.isStreaming }
        await ask("not taken")
        try await until("it is there again") { self.state.composerText == "not taken" }
    }

    func testTwoQuickAsksFromAnEmptyPageBothBegin() async throws {
        await launch()
        await ask("first send 120")
        await ask("second send 20")
        try await until("both have begun") { self.log.count { $0.hasPrefix("delivered") } == 2 && !self.state.isStreaming }
        XCTAssertEqual(turns.map(\.turn.prompt), ["first send 120", "second send 20"])
        XCTAssertEqual(turns.map(\.turn.markdown), ["Yes.", "Yes."])
    }
}
