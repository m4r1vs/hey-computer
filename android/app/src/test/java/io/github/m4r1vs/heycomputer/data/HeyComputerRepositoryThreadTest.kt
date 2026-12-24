package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.data.HeyComputerRepositoryEnrollTest.FakeKeys
import io.github.m4r1vs.heycomputer.data.HeyComputerRepositoryEnrollTest.FakeStore
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import io.github.m4r1vs.heycomputer.wire.Reply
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
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class HeyComputerRepositoryThreadTest {
    private val server = MockWebServer()
    private val httpClient = OkHttpClient.Builder().proxy(Proxy.NO_PROXY).build()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val requests = LinkedBlockingQueue<JsonObject>()

    /** Sent for every request, followed by `done`. */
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

    private suspend fun HeyComputerRepository.connected() {
        connectionState.first { it is WsConnectionState.Connected }
    }

    private suspend fun assertRefused(repository: HeyComputerRepository, message: String) {
        val turn = withTimeout(10_000) { repository.activeTurn.first { it != null && !it.isStreaming } }!!
        assertEquals(message, turn.errorMessage)
        assertFalse(turn.isCompleted)
    }
}
