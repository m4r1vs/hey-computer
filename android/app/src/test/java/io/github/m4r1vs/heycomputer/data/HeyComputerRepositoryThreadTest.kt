package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.data.HeyComputerRepositoryEnrollTest.FakeKeys
import io.github.m4r1vs.heycomputer.data.HeyComputerRepositoryEnrollTest.FakeStore
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.WsServerFrame
import java.net.Proxy
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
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

    /** Sent for every request, followed by `done`. */
    @Volatile
    private var reply: Reply? = null

    @Before
    fun setUp() {
        val listener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                webSocket.sendFrame(
                    WsServerFrame.Hello(protocolVersion = 2L, deviceId = "dev", role = DeviceRole.MOBILE),
                )
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val frame = InboundJson.decodeFromString(JsonObject.serializer(), text)
                if (frame["op"]?.jsonPrimitive?.content != "request") return
                val reqId = frame.getValue("req_id").jsonPrimitive.content
                requests.add(frame.getValue("request").jsonObject)
                reply?.let { webSocket.sendFrame(WsServerFrame.ReplyFrame(reqId = reqId, reply = it)) }
                webSocket.sendFrame(WsServerFrame.Done(reqId = reqId))
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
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

    private fun repository(): HeyComputerRepository {
        val url = server.url("/").toString()
        return HeyComputerRepository(
            applicationScope = scope,
            store = FakeStore(
                EnrollmentState(
                    dashboardBaseUrl = url,
                    apiBaseUrl = url,
                    deviceId = "dev",
                    deviceName = "Phone",
                    activeKeyAlias = "key",
                    certPem = "cert",
                ),
            ),
            keyProvider = FakeKeys(),
            httpClientProvider = object : HttpClientProvider {
                override val plainClient = httpClient
                override fun mtlsClientFor(alias: String, certPem: String) = httpClient
                override fun evictMtlsClient(alias: String) = Unit
            },
            enrollmentApi = EnrollmentApi(httpClient),
            wsClient = HeyComputerWsClient(scope = scope),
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
            """{"type":"history_feed","limit":50}""",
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
            """{"type":"history_feed","limit":50,"query":"train"}""",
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
            """{"type":"history_feed","limit":50}""",
            requests.poll(5, TimeUnit.SECONDS).toString(),
        )
        assertEquals(refreshedFeed, repository.cachedHistoryFeed.value)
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
        val turn = withTimeout(10_000) { repository.activeTurn.first { it != null && !it.isStreaming } }!!
        assertEquals(message, turn.errorMessage)
        assertFalse(turn.isCompleted)
    }
}
