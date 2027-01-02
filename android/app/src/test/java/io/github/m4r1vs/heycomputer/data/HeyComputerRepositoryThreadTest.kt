package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.control.FinishedTurnSummary
import io.github.m4r1vs.heycomputer.data.HeyComputerRepositoryEnrollTest.FakeKeys
import io.github.m4r1vs.heycomputer.data.HeyComputerRepositoryEnrollTest.FakeStore
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.widget.CardActionException
import io.github.m4r1vs.heycomputer.widget.CardCall
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.InboxMessage
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.ThreadRunState
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.TurnWidget
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import io.github.m4r1vs.heycomputer.wire.WsServerFrame
import java.net.Proxy
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class HeyComputerRepositoryThreadTest {
    private val server = MockWebServer()
    private val httpClient = OkHttpClient.Builder().proxy(Proxy.NO_PROXY).build()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val requests = LinkedBlockingQueue<JsonObject>()

    /** The requests that the phone has left. */
    private val left = LinkedBlockingQueue<String>()

    /** Sent for every request, followed by `done`. */
    @Volatile
    private var reply: Reply? = null

    /** By the type of the request, instead of [reply]. */
    private val replies = ConcurrentHashMap<String, Reply>()

    /** Sent before [reply]. */
    @Volatile
    private var stream: List<Reply> = emptyList()

    /** Neither `done` nor anything else comes after the [stream] of an ask. */
    @Volatile
    private var isStuck = false

    private val asks = LinkedBlockingQueue<String>()

    private lateinit var wsClient: HeyComputerWsClient

    /** The connection is lost where `done` would come. */
    @Volatile
    private var isCutOff = false

    private val listener = object : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            webSocket.sendFrame(
                WsServerFrame.Hello(protocolVersion = 2L, deviceId = "dev", role = DeviceRole.MOBILE),
            )
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            val frame = InboundJson.decodeFromString(JsonObject.serializer(), text)
            val op = frame["op"]?.jsonPrimitive?.content
            if (op == "cancel_request") left.add(frame.getValue("req_id").jsonPrimitive.content)
            if (op != "request") return
            val reqId = frame.getValue("req_id").jsonPrimitive.content
            requests.add(frame.getValue("request").jsonObject)
            val type = frame.getValue("request").jsonObject.getValue("type").jsonPrimitive.content
            val answers = replies[type]?.let(::listOf) ?: (stream + listOfNotNull(reply))
            for (each in answers) {
                webSocket.sendFrame(WsServerFrame.ReplyFrame(reqId = reqId, reply = each))
            }
            if (isStuck && type == "ask") {
                asks.add(reqId)
                return
            }
            if (isCutOff) {
                webSocket.close(1001, "going away")
                return
            }
            webSocket.sendFrame(WsServerFrame.Done(reqId = reqId))
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(code, reason)
        }
    }

    @Before
    fun setUp() {
        server.enqueue(MockResponse.Builder().webSocketUpgrade(listener).build())
        server.start()
    }

    @After
    fun tearDown() {
        scope.cancel()
        httpClient.dispatcher.cancelAll()
        httpClient.connectionPool.evictAll()
        server.close()
    }

    private fun WebSocket.sendFrame(frame: WsServerFrame) {
        send(OutboundJson.encodeToString(WsServerFrame.serializer(), frame))
    }

    private fun repository(isEnrolled: Boolean = true): HeyComputerRepository {
        val url = server.url("/").toString()
        return HeyComputerRepository(
            applicationScope = scope,
            store = FakeStore(
                EnrollmentState(
                    dashboardBaseUrl = url,
                    apiBaseUrl = url,
                    deviceId = "dev",
                    deviceName = "Phone",
                    activeKeyAlias = if (isEnrolled) "key" else "",
                    certPem = if (isEnrolled) "cert" else "",
                ),
            ),
            keyProvider = FakeKeys(),
            httpClientProvider = object : HttpClientProvider {
                override val plainClient = httpClient
                override fun mtlsClientFor(alias: String, certPem: String) = httpClient
                override fun evictMtlsClient(alias: String) = Unit
            },
            enrollmentApi = EnrollmentApi(httpClient),
            wsClient = HeyComputerWsClient(scope = scope).also { wsClient = it },
        )
    }

    /** The id is that of the first turn, so a request that ends there would leave out all others. */
    @Test
    fun asksForAPageOfTheWholeConversation() = runBlocking {
        reply = Reply.Conversation(turns = emptyList(), hasMore = true)
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        val page = withTimeout(10_000) { repository.fetchConversation(7L) }.getOrThrow()
        assertTrue(page.hasMore)
        assertEquals(
            """{"type":"conversation_get","id":7,"limit":20}""",
            requests.poll(5, TimeUnit.SECONDS).toString(),
        )

        withTimeout(10_000) { repository.fetchConversation(7L, before = 40L) }.getOrThrow()
        assertEquals(
            """{"type":"conversation_get","id":7,"before":40,"limit":20}""",
            requests.poll(5, TimeUnit.SECONDS).toString(),
        )
    }

    @Test
    fun aRefusedAskIsNotLeftRunning() = runBlocking {
        reply = Reply.Error(message = "queue is full")
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.startAsk("hello", InputSource.TYPED)
        assertRefused(repository, "queue is full")
    }

    @Test
    fun anAskSaysOnceWhetherItWasAccepted() = runBlocking {
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        val settled = LinkedBlockingQueue<Pair<String, Boolean>>()
        suspend fun ask(text: String) {
            repository.startAsk(text, InputSource.TYPED, onSettled = { settled.add(text to it) })
            repository.ended()
        }
        stream = listOf(Reply.Accepted(9L))
        reply = Reply.Failed(id = 9L, reason = FailReason.TIMEOUT, message = "It broke")
        ask("failed later")
        stream = emptyList()
        reply = Reply.Error(message = "queue is full")
        ask("refused")
        assertEquals("failed later" to true, settled.poll(5, TimeUnit.SECONDS))
        assertEquals("refused" to false, settled.poll(5, TimeUnit.SECONDS))
        assertTrue(settled.isEmpty())
    }

    @Test
    fun anAskThatTheNextOneCancelsBeforeItIsAcceptedIsLost() = runBlocking {
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        val settled = LinkedBlockingQueue<Pair<String, Boolean>>()
        isStuck = true
        repository.startAsk("first", InputSource.TYPED, onSettled = { settled.add("first" to it) })
        requests.poll(5, TimeUnit.SECONDS)
        assertTrue("not known yet", settled.isEmpty())
        repository.startAsk("next", InputSource.TYPED, onSettled = { settled.add("next" to it) })
        assertEquals("first" to false, settled.poll(5, TimeUnit.SECONDS))
        assertTrue(settled.isEmpty())
    }

    @Test
    fun onlyANudgeInterrupts() = runBlocking {
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.startAsk("by train", InputSource.TYPED, replyToTurnId = 9L, isNudge = true)
        val nudge = requests.poll(5, TimeUnit.SECONDS).toString()
        assertTrue(nudge, "\"interrupt\":true" in nudge && "\"reply_to\":9" in nudge)
        repository.startAsk("and then?", InputSource.TYPED, replyToTurnId = 9L)
        val followUp = requests.poll(5, TimeUnit.SECONDS).toString()
        assertTrue(followUp, "interrupt" !in followUp)
    }

    @Test
    fun aRefusedAttachIsNotLeftRunning() = runBlocking {
        reply = Reply.Error(message = "thread #7 is not active")
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.attachToConversation(7L)
        assertRefused(repository, "thread #7 is not active")
    }

    @Test
    fun anAttachWithoutALastReplyIsNotLeftRunning() = runBlocking {
        reply = null
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.attachToConversation(7L)
        assertRefused(repository, "The live view ended. Refresh to see the answer.")
    }

    @Test
    fun fetchHistoryFeedCachesItemsAndNarrowLimitPreservesThem() = runBlocking {
        val item1 = historyItem(id = 11L, conversationId = 1L, title = "First")
        val item2 = historyItem(id = 21L, conversationId = 2L, title = "Second")
        val active1 = activeThread(id = 31L, conversationId = 3L, title = "Running 1")
        val active2 = activeThread(id = 41L, conversationId = 4L, title = "Running 2")

        reply = Reply.HistoryFeed(nowMs = 100L, items = listOf(item1, item2), activeThreads = listOf(active1))
        val repository = repository()
        withTimeout(10_000) { repository.connected() }

        assertTrue(withTimeout(10_000) { repository.fetchHistoryFeed(limit = 20L) }.isSuccess)
        assertEquals(
            Reply.HistoryFeed(nowMs = 100L, items = listOf(item1, item2), activeThreads = listOf(active1)),
            repository.cachedHistoryFeed.value,
        )

        // ThreadDetailScreen probes active threads with limit = 1; existing cached items must stay intact.
        reply = Reply.HistoryFeed(nowMs = 200L, items = listOf(item1), activeThreads = listOf(active2))
        assertTrue(withTimeout(10_000) { repository.fetchHistoryFeed(limit = 1L) }.isSuccess)
        assertEquals(
            Reply.HistoryFeed(nowMs = 200L, items = listOf(item1, item2), activeThreads = listOf(active2)),
            repository.cachedHistoryFeed.value,
        )

        assertTrue(withTimeout(10_000) { repository.fetchHistoryFeed(limit = 10L) }.isSuccess)
        assertEquals(
            Reply.HistoryFeed(nowMs = 200L, items = listOf(item1), activeThreads = listOf(active2)),
            repository.cachedHistoryFeed.value,
        )
    }

    @Test
    fun fetchHistoryFeedWithQuerySendsQueryAndDoesNotOverwriteCache() = runBlocking {
        val unfiltered1 = historyItem(id = 11L, conversationId = 1L, title = "Unfiltered 1")
        val unfiltered2 = historyItem(id = 21L, conversationId = 2L, title = "Unfiltered 2")
        val trainMatch = historyItem(id = 31L, conversationId = 3L, title = "Next train to the office")
        val initialFeed = Reply.HistoryFeed(
            nowMs = 100L,
            items = listOf(unfiltered1, unfiltered2),
            activeThreads = emptyList(),
        )

        reply = initialFeed
        val repository = repository()
        withTimeout(10_000) { repository.connected() }

        assertTrue(withTimeout(10_000) { repository.fetchHistoryFeed(limit = 50L) }.isSuccess)
        assertEquals(
            """{"type":"history_feed","limit":50,"include_failed":true}""",
            requests.poll(5, TimeUnit.SECONDS).toString(),
        )
        assertEquals(initialFeed, repository.cachedHistoryFeed.value)

        val searchFeed = Reply.HistoryFeed(
            nowMs = 200L,
            items = listOf(trainMatch),
            activeThreads = emptyList(),
        )
        reply = searchFeed
        val searchResult = withTimeout(10_000) {
            repository.fetchHistoryFeed(limit = 50L, query = "  train  ")
        }.getOrThrow()

        assertEquals(searchFeed, searchResult)
        assertEquals(
            """{"type":"history_feed","limit":50,"include_failed":true,"query":"train"}""",
            requests.poll(5, TimeUnit.SECONDS).toString(),
        )
        assertEquals(initialFeed, repository.cachedHistoryFeed.value)

        val refreshedFeed = Reply.HistoryFeed(
            nowMs = 300L,
            items = listOf(unfiltered1, unfiltered2, trainMatch),
            activeThreads = emptyList(),
        )
        reply = refreshedFeed
        assertTrue(
            withTimeout(10_000) { repository.fetchHistoryFeed(limit = 50L, query = "   ") }.isSuccess,
        )
        assertEquals(
            """{"type":"history_feed","limit":50,"include_failed":true}""",
            requests.poll(5, TimeUnit.SECONDS).toString(),
        )
        assertEquals(refreshedFeed, repository.cachedHistoryFeed.value)
    }

    @Test
    fun aFollowUpIsQueuedBesideTheRunningTurn() = runBlocking {
        replies["ask"] = Reply.Accepted(id = 10L)
        isStuck = true
        val repository = repository()
        withTimeout(10_000) { repository.connected() }

        val queued = withTimeout(10_000) { repository.queueFollowUp(" And back? ", InputSource.VOICE, replyToTurnId = 9L) }

        assertEquals(10L, queued.getOrThrow())
        val sent = requests.poll(5, TimeUnit.SECONDS)!!
        assertEquals("And back?", sent.getValue("text").jsonPrimitive.content)
        assertEquals("9", sent.getValue("reply_to").jsonPrimitive.content)
        assertEquals(emptySet<String>(), sent.keys intersect setOf("interrupt", "wait", "new"))
        // The server would read the answer aloud where it runs if nobody streamed it. The stream that is followed
        // here stays the one of the running turn, and the server is told that it can stop to send this one.
        assertEquals("true", sent.getValue("stream").jsonPrimitive.content)
        assertEquals(asks.poll(5, TimeUnit.SECONDS), left.poll(5, TimeUnit.SECONDS))
        assertNull(repository.activeTurn.value)
    }

    /** Two devices show the same: what one of them queues or removes comes to both on the stream. */
    @Test
    fun whatWaitsIsWhatTheStreamSays() = runBlocking {
        fun message(turnId: Long) = InboxMessage(atMs = 0L, from = "user", text = "And back?", turnId = turnId)
        stream = listOf(
            Reply.ThreadSnapshot(5L, 9L, ThreadRunState.RUNNING, "Hi", "", queuedMessages = listOf(message(10L), message(11L))),
            Reply.InboxQueued(5L, message(12L)),
            Reply.InboxRemoved(5L, turnId = 10L),
            Reply.InboxRemoved(5L, turnId = 11L, takenIn = true),
        )
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.attachToConversation(5L)
        val turn = repository.ended()
        assertEquals(listOf(12L), turn.waiting.map { it.turnId })
        assertEquals(listOf(11L), turn.takenIn.map { it.turnId })
    }

    @Test
    fun whatHasBegunIsNotTakenBack() = runBlocking {
        val repository = repository()
        withTimeout(10_000) { repository.connected() }

        replies["cancel"] = Reply.Cancelled(id = 10L)
        assertEquals(true, withTimeout(10_000) { repository.removeQueued(10L) }.getOrThrow())
        replies["cancel"] = Reply.Cancelled(id = null)
        assertEquals(false, withTimeout(10_000) { repository.removeQueued(10L) }.getOrThrow())
        assertEquals("""{"type":"cancel","id":10}""", requests.poll(5, TimeUnit.SECONDS).toString())
    }

    @Test
    fun whatIsOpenedLosesItsMarkAtOnce() = runBlocking {
        val marked = listOf(historyItem(11L, 1L, "One"), historyItem(21L, 2L, "Two")).map { it.copy(unseen = true) }
        replies["history_feed"] = Reply.HistoryFeed(nowMs = 1L, items = marked, activeThreads = emptyList())
        replies["turn_seen"] = Reply.Ok(message = "")
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        withTimeout(10_000) { repository.fetchHistoryFeed(limit = 50L) }
        requests.clear()

        repository.markSeen(conversationId = 1L, turnId = 11L)

        assertEquals(listOf(false, true), repository.cachedHistoryFeed.value?.items?.map { it.unseen })
        assertEquals("""{"type":"turn_seen","id":11}""", requests.poll(5, TimeUnit.SECONDS).toString())
    }

    @Test
    fun fetchConversationCachesTurnsKeepsRicherEntryAndClearsOnUnenroll() = runBlocking {
        val turn1 = turnRecord(id = 70L, conversationId = 7L, answer = "First answer")
        val turn2 = turnRecord(id = 71L, conversationId = 7L, answer = "Second answer")
        val turn2Refreshed = turnRecord(id = 71L, conversationId = 7L, answer = "Second answer updated")

        reply = Reply.Conversation(turns = listOf(turn1, turn2), hasMore = false)
        val repository = repository()
        withTimeout(10_000) { repository.connected() }

        assertTrue(withTimeout(10_000) { repository.fetchConversation(7L, limit = 20L) }.isSuccess)
        assertEquals(LoadedTurns(listOf(turn1, turn2), hasMore = false), repository.cachedConversation(7L))

        // Narrow prefetch (limit = 1) with the same latest turn refreshes it without discarding older turns.
        reply = Reply.Conversation(turns = listOf(turn2Refreshed), hasMore = true)
        assertTrue(withTimeout(10_000) { repository.fetchConversation(7L, limit = 1L) }.isSuccess)
        assertEquals(
            LoadedTurns(listOf(turn1, turn2Refreshed), hasMore = false),
            repository.cachedConversation(7L),
        )

        reply = Reply.HistoryFeed(nowMs = 300L, items = listOf(historyItem(11L, 1L, "First")), activeThreads = emptyList())
        assertTrue(withTimeout(10_000) { repository.fetchHistoryFeed(limit = 20L) }.isSuccess)
        assertEquals(300L, repository.cachedHistoryFeed.value?.nowMs)

        repository.unenroll()
        assertNull(repository.cachedHistoryFeed.value)
        assertNull(repository.cachedConversation(7L))
    }

    @Test
    fun widgetsOfAStreamAreKeptWhenTheAnswerHasNone() {
        // The first one comes before the text with its slot, and two may have one id.
        val second = TRAINS.copy(title = "Trains back")
        val turn = finishedAsk(
            Reply.Widget(id = 9L, widget = TRAINS),
            Reply.Chunk(id = 9L, text = "::widget[trains]"),
            Reply.Widget(id = 9L, widget = second),
            Reply.Answer(id = 9L, text = "::widget[trains]"),
        )
        assertEquals(listOf(TRAINS, second), turn.widgets)
        assertEquals("::widget[trains]", turn.streamedMarkdown)
        assertTrue(turn.isCompleted)
    }

    @Test
    fun widgetsOfTheAnswerReplaceTheStreamedOnes() {
        val turn = finishedAsk(
            Reply.Widget(id = 9L, widget = TRAINS),
            Reply.Answer(id = 9L, text = "", widgets = listOf(PLAN)),
        )
        assertEquals(listOf(PLAN), turn.widgets)
    }

    @Test
    fun aResetTakesBackTheWidgets() {
        val turn = finishedAsk(
            Reply.Widget(id = 9L, widget = TRAINS),
            Reply.Reset(id = 9L),
            Reply.Widget(id = 9L, widget = PLAN),
            Reply.Answer(id = 9L, text = "Done."),
        )
        assertEquals(listOf(PLAN), turn.widgets)
    }

    @Test
    fun aFailedTurnKeepsItsWidgetsLikeItsText() {
        val turn = finishedAsk(
            Reply.Chunk(id = 9L, text = "Leave by"),
            Reply.Widget(id = 9L, widget = TRAINS),
            Reply.Failed(id = 9L, reason = FailReason.TIMEOUT, message = "too slow"),
        )
        assertEquals("too slow", turn.errorMessage)
        assertEquals("Leave by", turn.streamedMarkdown)
        assertEquals(listOf(TRAINS), turn.widgets)
    }

    @Test
    fun aLostConnectionKeepsTheWidgetsAndTheNextAttachReplacesThem() = runBlocking {
        server.enqueue(MockResponse.Builder().webSocketUpgrade(listener).build())
        stream = listOf(Reply.Chunk(id = 9L, text = "Leave by"), Reply.Widget(id = 9L, widget = TRAINS))
        isCutOff = true
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.startAsk("trains", InputSource.TYPED)
        val lost = repository.ended()
        assertTrue(lost.errorMessage != null)
        assertEquals("Leave by", lost.streamedMarkdown)
        assertEquals(listOf(TRAINS), lost.widgets)

        // Watched like the turn of another device: what came before is in the snapshot.
        isCutOff = false
        stream = listOf(
            Reply.ThreadSnapshot(
                conversationId = 7L,
                turnId = 9L,
                status = ThreadRunState.RUNNING,
                request = "trains",
                textSoFar = "Leave by ",
                widgets = listOf(TRAINS),
            ),
            Reply.Widget(id = 9L, widget = PLAN),
        )
        reply = Reply.Answer(id = 9L, text = "Leave by 08:55.")
        withTimeout(10_000) {
            repository.connectionState.first { it !is WsConnectionState.Connected }
            repository.connected()
        }
        repository.attachToConversation(7L)
        val watched = repository.ended()
        assertTrue(watched.isCompleted)
        assertEquals(listOf(TRAINS, PLAN), watched.widgets)
    }

    @Test
    fun aWatchedTurnShowsWhatAPersonAskedFor() = runBlocking {
        stream = listOf(
            Reply.ThreadSnapshot(
                conversationId = 7L,
                turnId = 9L,
                status = ThreadRunState.RUNNING,
                request = "Enact the plan",
                textSoFar = "",
            ),
        )
        reply = Reply.Answer(id = 9L, text = "Done.")
        val typed = turnRecord(9L, 7L, "").copy(request = "Enact the plan")
        val repository = repository()
        withTimeout(10_000) { repository.connected() }

        replies["turn_get"] = Reply.Turn(typed)
        repository.attachToConversation(7L)
        withTimeout(10_000) { repository.activeTurn.first { it?.promptText == "Enact the plan" } }

        // The words for the agent are nobody's, and must not be there for a moment either.
        replies["turn_get"] = Reply.Turn(typed.copy(startedByAction = "plan.confirm"))
        requests.clear()
        repository.attachToConversation(7L)
        val seen = mutableListOf<String?>()
        val watching = launch(Dispatchers.Unconfined) { repository.activeTurn.collect { seen += it?.promptText } }
        while (requests.poll(10, TimeUnit.SECONDS)!!.getValue("type").jsonPrimitive.content != "turn_get") Unit
        withTimeout(10_000) { repository.fetchTurn(9L) }
        watching.cancel()
        assertTrue(seen.toString(), seen.all { it.isNullOrEmpty() })
    }

    @Test
    fun aTurnThatControlledThePhoneIsShownWithItsWidgets() {
        val repository = repository()
        repository.showCompletedTurn(
            FinishedTurnSummary(
                turnId = 9L,
                conversationId = 7L,
                promptText = "trains",
                answerMarkdown = "",
                widgets = listOf(TRAINS),
            ),
        )
        assertEquals(listOf(TRAINS), repository.activeTurn.value?.widgets)
    }

    /** The turn at the end of an ask that is answered with [replies]. */
    private fun finishedAsk(vararg replies: Reply): ActiveTurnSnapshot = runBlocking {
        stream = replies.toList()
        val repository = repository()
        withTimeout(10_000) { repository.connected() }
        repository.startAsk("trains", InputSource.TYPED)
        repository.ended()
    }

    private suspend fun HeyComputerRepository.ended(): ActiveTurnSnapshot =
        withTimeout(10_000) { activeTurn.first { it != null && !it.isStreaming } }!!

    private fun historyItem(id: Long, conversationId: Long, title: String) = HistoryItem(
        id = id,
        conversationId = conversationId,
        turnCount = 1L,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        origin = TurnOrigin.TYPED,
        createdAtMs = id,
        createdLocal = "2026-01-01 12:00",
        createdDate = "2026-01-01",
        relativeTime = "5m",
        title = title,
        requestPreview = title,
        answerPreview = "Answer",
        widgetCount = 0L,
        hasAnswer = true,
    )

    private fun activeThread(id: Long, conversationId: Long, title: String) = HistoryActiveThread(
        id = id,
        conversationId = conversationId,
        lane = Lane.THREAD,
        status = TurnStatus.RUNNING,
        createdAtMs = id,
        elapsedSecs = 10L,
        title = title,
        request = title,
        origin = TurnOrigin.TYPED,
    )

    private fun turnRecord(id: Long, conversationId: Long, answer: String) = TurnRecord(
        id = id,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        conversationId = conversationId,
        createdAtMs = id,
        request = "Prompt $id",
        answer = answer,
    )

    private suspend fun HeyComputerRepository.connected() {
        connectionState.first { it is WsConnectionState.Connected }
    }

    private suspend fun assertRefused(repository: HeyComputerRepository, message: String) {
        val turn = repository.ended()
        assertEquals(message, turn.errorMessage)
        assertFalse(turn.isCompleted)
    }

    /** As a renewal of the certificate does it. The question must not be sent again. */
    private suspend fun askAndRenew(): HeyComputerRepository {
        server.enqueue(MockResponse.Builder().webSocketUpgrade(listener).build())
        val repository = repository()
        withTimeout(5_000) { repository.connected() }
        stream = listOf(Reply.Accepted(9L), Reply.Chunk(9L, "On "))
        isStuck = true
        repository.startAsk("Hi", InputSource.TYPED, replyToTurnId = null, forceNew = true, isNudge = false)
        withTimeout(5_000) { repository.activeTurn.first { it?.streamedMarkdown == "On " } }
        wsClient.reconnectWith(server.url("/v1/ws").toString().replaceFirst("http", "ws"), httpClient)
        return repository
    }

    private fun askedTexts() =
        requests.filter { it.getValue("type").jsonPrimitive.content == "ask" }.map { it.getValue("text").jsonPrimitive.content }

    @Test
    fun anAnswerIsTakenUpOverANewConnection() = runBlocking {
        val running = turnRecord(9L, 5L, "").copy(status = TurnStatus.RUNNING)
        replies["turn_get"] = Reply.Turn(running)
        replies["attach"] = Reply.ThreadSnapshot(5L, 9L, ThreadRunState.RUNNING, "Hi", "On it")
        val repository = askAndRenew()
        val turn = withTimeout(5_000) { repository.activeTurn.first { it?.streamedMarkdown == "On it" } }!!
        assertEquals(5L, turn.conversationId)
        assertEquals("Hi", turn.promptText)
        assertEquals(listOf("Hi"), askedTexts())
    }

    @Test
    fun anAnswerThatCameMeanwhileIsShown() = runBlocking {
        replies["turn_get"] = Reply.Turn(turnRecord(9L, 5L, "On it."))
        val repository = askAndRenew()
        val turn = withTimeout(5_000) { repository.activeTurn.first { it?.isStreaming == false } }!!
        assertTrue(turn.isCompleted)
        assertNull(turn.errorMessage)
        assertEquals("On it.", turn.streamedMarkdown)
        assertEquals(listOf("Hi"), askedTexts())
    }

    private fun press() = CardCall(
        Request.WidgetAction(1L, "widget-2", "abc", "confirm", mapOf("task.0" to JsonPrimitive(true)), "press-0001"),
        conversationId = 1L,
        label = "Activate plan",
    )

    @Test
    fun aCardActionWithoutATurnChangesTheCard() = runBlocking {
        val repository = repository()
        withTimeout(5_000) { repository.connectionState.first { it is WsConnectionState.Connected } }
        val done = PLAN.copy(title = "Done")
        val changed = async(Dispatchers.Unconfined) { repository.changedCards.first() }
        reply = Reply.WidgetActionResult("press-0001", "done", widgets = listOf(TurnWidget(1L, done)))
        val result = withTimeout(5_000) { repository.runCardAction(press()) }
        assertEquals("done", result?.outcome)
        assertEquals(listOf(TurnWidget(1L, done)), withTimeout(5_000) { changed.await() })
        assertNull("it started no turn", repository.activeTurn.value)
        val sent = requests.poll(5, TimeUnit.SECONDS)!!
        assertEquals("widget_action", sent.getValue("type").jsonPrimitive.content)
        assertEquals("true", sent.getValue("values").jsonObject.getValue("task.0").jsonPrimitive.content)
        assertEquals("press-0001", sent.getValue("action_id").jsonPrimitive.content)
    }

    @Test
    fun aCardActionThatStartsATurnShowsIt() = runBlocking {
        val repository = repository()
        withTimeout(5_000) { repository.connectionState.first { it is WsConnectionState.Connected } }
        stream = listOf(Reply.Accepted(9L), Reply.Chunk(9L, "On it"), Reply.WidgetActionResult("press-0001", "done"))
        reply = Reply.Answer(9L, "Activated", conversationId = 1L)
        assertNull(withTimeout(5_000) { repository.runCardAction(press()) })
        val turn = withTimeout(5_000) { repository.activeTurn.first { it?.isCompleted == true } }!!
        assertEquals(9L, turn.turnId)
        assertEquals(1L, turn.conversationId)
        assertEquals("Activate plan", turn.promptText)
        assertEquals("the words are not the request", CardKey(1L, "widget-2"), turn.startedBy)
        assertEquals("Activated", turn.streamedMarkdown)
    }

    /** The answer was lost the first time, and the turn that it was for goes on. */
    @Test
    fun aRepeatedCardActionFollowsItsTurn() = runBlocking {
        val repository = repository()
        withTimeout(5_000) { repository.connectionState.first { it is WsConnectionState.Connected } }
        val turn = turnRecord(9L, 1L, "Activated")
        replies["widget_action"] = Reply.WidgetActionResult("press-0001", "done", startedTurn = 9L, repeated = true)
        replies["turn_get"] = Reply.Turn(turn)
        assertNull(withTimeout(5_000) { repository.runCardAction(press()) })
        val shown = withTimeout(5_000) { repository.activeTurn.first { it?.isStreaming == false } }!!
        assertTrue(shown.isCompleted)
        assertEquals(9L, shown.turnId)
        assertEquals("Activated", shown.streamedMarkdown)
    }

    @Test
    fun aCardActionIsNotKeptForLater() = runBlocking {
        val refused = runCatching { repository(isEnrolled = false).runCardAction(press()) }.exceptionOrNull()
        assertFalse((refused as CardActionException).isAnswerLost)
        assertTrue(requests.isEmpty())
    }

    private companion object {
        val TRAINS = WidgetSpec(id = "trains", kind = "transit_board", title = "Trains")
        val PLAN = WidgetSpec(id = "widget-2", kind = "day_plan", title = "Today")
    }
}
