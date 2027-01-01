package io.github.m4r1vs.heycomputer.net

import io.github.m4r1vs.heycomputer.wire.Actor
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.NodeCapabilities
import io.github.m4r1vs.heycomputer.wire.NodeExecAuth
import io.github.m4r1vs.heycomputer.wire.NodePresence
import io.github.m4r1vs.heycomputer.wire.NodePresentation
import io.github.m4r1vs.heycomputer.wire.NodePresentationKind
import io.github.m4r1vs.heycomputer.wire.NodeRpc
import io.github.m4r1vs.heycomputer.wire.NodeRpcResult
import io.github.m4r1vs.heycomputer.wire.NodeUrgency
import io.github.m4r1vs.heycomputer.wire.NotificationAction
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.PhoneClockAction
import io.github.m4r1vs.heycomputer.wire.PushEvent
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.WsServerFrame
import java.io.IOException
import java.net.Proxy
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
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
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

class HeyComputerWsClientTest {
    private lateinit var server: MockWebServer
    private lateinit var httpClient: OkHttpClient
    private lateinit var clientScope: CoroutineScope

    @Before
    fun setUp() {
        server = MockWebServer()
        server.start()
        httpClient = OkHttpClient.Builder()
            .proxy(Proxy.NO_PROXY)
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()
        clientScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    }

    @After
    fun tearDown() {
        clientScope.cancel()
        httpClient.dispatcher.cancelAll()
        httpClient.connectionPool.evictAll()
        server.close()
    }

    private fun wsUrl(): String =
        server.url("/v1/ws").toString().replaceFirst("http://", "ws://")

    /** What a server answers to each request, apart from [Request.TurnSeen] as an [isOld] one does not know it. */
    private fun serverThat(isOld: Boolean, got: MutableList<String>) = object : WebSocketListener() {
        private fun WebSocket.sendFrame(frame: WsServerFrame) {
            send(OutboundJson.encodeToString(WsServerFrame.serializer(), frame))
        }

        override fun onOpen(webSocket: WebSocket, response: Response) {
            webSocket.sendFrame(WsServerFrame.Hello(protocolVersion = 2L, deviceId = "dev", role = DeviceRole.MOBILE))
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            val frame = InboundJson.decodeFromString(JsonObject.serializer(), text)
            if (frame["op"]?.jsonPrimitive?.contentOrNull != "request") return
            val type = frame.getValue("request").jsonObject.getValue("type").jsonPrimitive.content
            got += type
            if (isOld && type == "turn_seen") {
                // The frame cannot be read, and so neither can the id in it.
                webSocket.sendFrame(WsServerFrame.Error(message = "invalid WebSocket frame: unknown variant `turn_seen`"))
                return
            }
            val reqId = frame.getValue("req_id").jsonPrimitive.content
            webSocket.sendFrame(WsServerFrame.ReplyFrame(reqId = reqId, reply = Reply.Ok(message = "")))
            webSocket.sendFrame(WsServerFrame.Done(reqId = reqId))
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(code, reason)
        }
    }

    @Test
    fun anOlderServerIsToldOnceWhatWasSeenAndStillAnswersTheRest() = runBlocking {
        val got = Collections.synchronizedList(mutableListOf<String>())
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverThat(isOld = true, got)).build())
        val client = HeyComputerWsClient(scope = clientScope, seenTimeoutMs = 200L)
        client.start(wsUrl(), httpClient)

        // More than can wait for an answer at the same time.
        withTimeout(10_000) { (1L..40L).map { async { client.tellSeen(it) } }.awaitAll() }
        assertEquals(listOf("turn_seen"), got.toList())

        val reply = withTimeout(5_000) { client.sendRequest(Request.Status).toList() }
        assertEquals(listOf(Reply.Ok(message = "")), reply)
        client.stop()
    }

    @Test
    fun aServerThatWasRenewedIsToldAgain() = runBlocking {
        val got = Collections.synchronizedList(mutableListOf<String>())
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverThat(isOld = true, got)).build())
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverThat(isOld = false, got)).build())
        val client = HeyComputerWsClient(scope = clientScope, seenTimeoutMs = 200L)
        client.start(wsUrl(), httpClient)
        withTimeout(5_000) { client.tellSeen(1L) }

        client.reconnectWith(wsUrl(), httpClient)
        withTimeout(5_000) { for (turnId in 2L..3L) client.tellSeen(turnId) }

        assertEquals(List(3) { "turn_seen" }, got.toList())
        client.stop()
    }

    @Test
    fun helloHandshakeAndMultiplexedAskStream() = runBlocking {
        val receivedRequests = Collections.synchronizedList(mutableListOf<JsonObject>())
        val serverListener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                val hello = OutboundJson.encodeToString(
                    WsServerFrame.serializer(),
                    WsServerFrame.Hello(
                        protocolVersion = 2L,
                        deviceId = "dev-123",
                        role = DeviceRole.MOBILE,
                    ),
                )
                webSocket.send(hello)
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val obj = InboundJson.decodeFromString(JsonObject.serializer(), text)
                receivedRequests.add(obj)
                if (obj["op"]?.jsonPrimitive?.contentOrNull == "request") {
                    val reqId = obj["req_id"]!!.jsonPrimitive.content
                    val replies = listOf(
                        Reply.Accepted(id = 7L),
                        Reply.Progress(id = 7L, status = "thinking"),
                        Reply.Chunk(id = 7L, text = "draft "),
                        Reply.Reset(id = 7L),
                        Reply.Question(
                            id = 7L,
                            conversationId = 99L,
                            question = PendingQuestion(
                                question = "Continue?",
                                kind = QuestionKind.YES_NO,
                                askedAtMs = 1_000L,
                            ),
                        ),
                        Reply.Answer(
                            id = 7L,
                            text = "final answer",
                            conversationId = 99L,
                        ),
                    )
                    for (reply in replies) {
                        webSocket.send(
                            OutboundJson.encodeToString(
                                WsServerFrame.serializer(),
                                WsServerFrame.ReplyFrame(reqId = reqId, reply = reply),
                            ),
                        )
                    }
                    webSocket.send(
                        OutboundJson.encodeToString(
                            WsServerFrame.serializer(),
                            WsServerFrame.Done(reqId = reqId),
                        ),
                    )
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())

        val wsClient = HeyComputerWsClient(scope = clientScope)
        try {
            wsClient.start(wsUrl(), httpClient)
            val connected = withTimeout(5_000L) {
                wsClient.connectionState.first { it is WsConnectionState.Connected }
            } as WsConnectionState.Connected
            assertEquals("dev-123", connected.deviceId)
            assertEquals(DeviceRole.MOBILE, connected.role)

            val receivedReplies = withTimeout(5_000L) {
                wsClient.sendRequest(
                    Request.Ask(text = "hello", source = InputSource.VOICE, stream = true),
                ).toList()
            }

            assertEquals(6, receivedReplies.size)
            assertEquals(Reply.Accepted(7L), receivedReplies[0])
            assertEquals(Reply.Progress(7L, "thinking"), receivedReplies[1])
            assertEquals(Reply.Chunk(7L, "draft "), receivedReplies[2])
            assertEquals(Reply.Reset(7L), receivedReplies[3])
            assertTrue(receivedReplies[4] is Reply.Question)
            assertEquals(Reply.Answer(id = 7L, text = "final answer", conversationId = 99L), receivedReplies[5])

            val firstRequest = receivedRequests.first()
            assertEquals("request", firstRequest["op"]?.jsonPrimitive?.contentOrNull)
            val inner = firstRequest["request"]!!.jsonObject
            assertEquals("ask", inner["type"]?.jsonPrimitive?.contentOrNull)
            assertEquals("voice", inner["source"]?.jsonPrimitive?.contentOrNull)
            assertEquals("true", inner["stream"]?.jsonPrimitive?.contentOrNull)
        } finally {
            wsClient.stop()
        }
    }

    /** Otherwise whoever waits for the answer would wait for good. */
    @Test
    fun aNewConnectionEndsWhatWaitsOnTheOldOne() = runBlocking {
        val asked = CompletableDeferred<Unit>()
        val silent = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                val hello = WsServerFrame.Hello(protocolVersion = 2L, deviceId = "dev-123", role = DeviceRole.MOBILE)
                webSocket.send(OutboundJson.encodeToString(WsServerFrame.serializer(), hello))
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                if ("status" in text) asked.complete(Unit)
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
        repeat(2) { server.enqueue(MockResponse.Builder().webSocketUpgrade(silent).build()) }
        val wsClient = HeyComputerWsClient(scope = clientScope)
        try {
            wsClient.start(wsUrl(), httpClient)
            val answer = async(Dispatchers.IO) { runCatching { wsClient.sendRequest(Request.Status).toList() } }
            withTimeout(5_000L) { asked.await() }
            wsClient.reconnectWith(wsUrl(), httpClient)
            assertTrue(withTimeout(5_000L) { answer.await() }.exceptionOrNull() is IOException)
        } finally {
            wsClient.stop()
        }
    }

    @Test
    fun explicitCancelRequestUsesRequestCancel() = runBlocking {
        val capturedRequest = Collections.synchronizedList(mutableListOf<JsonObject>())
        val serverListener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                webSocket.send(
                    OutboundJson.encodeToString(
                        WsServerFrame.serializer(),
                        WsServerFrame.Hello(protocolVersion = 2L, deviceId = "dev-1", role = DeviceRole.MOBILE),
                    ),
                )
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val obj = InboundJson.decodeFromString(JsonObject.serializer(), text)
                capturedRequest.add(obj)
                if (obj["op"]?.jsonPrimitive?.contentOrNull == "request") {
                    val reqId = obj["req_id"]!!.jsonPrimitive.content
                    webSocket.send(
                        OutboundJson.encodeToString(
                            WsServerFrame.serializer(),
                            WsServerFrame.ReplyFrame(reqId = reqId, reply = Reply.Cancelled(id = 42L)),
                        ),
                    )
                    webSocket.send(
                        OutboundJson.encodeToString(
                            WsServerFrame.serializer(),
                            WsServerFrame.Done(reqId = reqId),
                        ),
                    )
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())

        val wsClient = HeyComputerWsClient(scope = clientScope)
        try {
            wsClient.start(wsUrl(), httpClient)
            val replies = withTimeout(5_000L) {
                wsClient.sendRequest(Request.Cancel(id = 42L)).toList()
            }
            assertEquals(listOf(Reply.Cancelled(id = 42L)), replies)

            val frame = capturedRequest.first()
            assertEquals("request", frame["op"]?.jsonPrimitive?.contentOrNull)
            val inner = frame["request"]!!.jsonObject
            assertEquals("cancel", inner["type"]?.jsonPrimitive?.contentOrNull)
            assertEquals("42", inner["id"]?.jsonPrimitive?.contentOrNull)
        } finally {
            wsClient.stop()
        }
    }

    @Test
    fun revocationClose4403StopsReconnectAndInvokesCallback() = runBlocking {
        val revokedCount = AtomicInteger(0)
        val openCount = AtomicInteger(0)
        val revokedLatch = CountDownLatch(1)

        val serverListener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                openCount.incrementAndGet()
                webSocket.close(4403, "revoked")
            }
        }
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())
        // Enqueue a second upgrade that must never be consumed if reconnect stops.
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())

        val wsClient = HeyComputerWsClient(
            scope = clientScope,
            onRevoked = {
                revokedCount.incrementAndGet()
                revokedLatch.countDown()
            },
            reconnectBaseMs = 50L,
            reconnectMaxMs = 100L,
        )
        try {
            wsClient.start(wsUrl(), httpClient)
            assertTrue("Expected onRevoked callback", revokedLatch.await(5, TimeUnit.SECONDS))

            val state = withTimeout(5_000L) {
                wsClient.connectionState.first { it is WsConnectionState.Revoked }
            }
            assertEquals(WsConnectionState.Revoked, state)

            // Wait longer than several backoff intervals to confirm no reconnect happens.
            kotlinx.coroutines.delay(400L)
            assertEquals(1, revokedCount.get())
            assertEquals(1, openCount.get())
            assertEquals(1, server.requestCount)

            try {
                wsClient.sendRequest(Request.Status).toList()
                fail("Expected DeviceRevokedException")
            } catch (_: DeviceRevokedException) {
                // Expected.
            }
        } finally {
            wsClient.stop()
        }
    }

    @Test
    fun pingSentAndPongHandled() = runBlocking {
        val pingLatch = CountDownLatch(1)
        val serverListener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                webSocket.send(
                    OutboundJson.encodeToString(
                        WsServerFrame.serializer(),
                        WsServerFrame.Hello(protocolVersion = 2L, deviceId = "dev-ping", role = DeviceRole.MOBILE),
                    ),
                )
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val obj = InboundJson.decodeFromString(JsonObject.serializer(), text)
                if (obj["op"]?.jsonPrimitive?.contentOrNull == "ping") {
                    val tsMs = obj["ts_ms"]?.jsonPrimitive?.contentOrNull?.toLongOrNull()
                    webSocket.send(
                        OutboundJson.encodeToString(
                            WsServerFrame.serializer(),
                            WsServerFrame.Pong(tsMs = tsMs),
                        ),
                    )
                    pingLatch.countDown()
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())

        val wsClient = HeyComputerWsClient(
            scope = clientScope,
            pingIntervalMs = 100L,
        )
        try {
            wsClient.start(wsUrl(), httpClient)
            withTimeout(5_000L) {
                wsClient.connectionState.first { it is WsConnectionState.Connected }
            }
            assertTrue("Expected ping frame from client", pingLatch.await(5, TimeUnit.SECONDS))
            // Confirm client stays connected after receiving pong.
            kotlinx.coroutines.delay(150L)
            assertTrue(wsClient.connectionState.value is WsConnectionState.Connected)
        } finally {
            wsClient.stop()
        }
    }

    @Test
    fun sendsNodePresenceReceivesRpcRequestAndReplies() = runBlocking {
        val presenceLatch = CountDownLatch(1)
        val responseLatch = CountDownLatch(1)
        val receivedFrames = Collections.synchronizedList(mutableListOf<JsonObject>())
        val serverListener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                webSocket.send(
                    OutboundJson.encodeToString(
                        WsServerFrame.serializer(),
                        WsServerFrame.Hello(
                            protocolVersion = 2L,
                            deviceId = "dev-rpc",
                            role = DeviceRole.MOBILE,
                        ),
                    ),
                )
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val obj = InboundJson.decodeFromString(JsonObject.serializer(), text)
                receivedFrames.add(obj)
                when (obj["op"]?.jsonPrimitive?.contentOrNull) {
                    "node_presence" -> {
                        presenceLatch.countDown()
                        webSocket.send(
                            OutboundJson.encodeToString(
                                WsServerFrame.serializer(),
                                WsServerFrame.NodeRpcRequestFrame(
                                    rpcId = "rpc-99",
                                    rpc = NodeRpc.PhoneClock(
                                        action = PhoneClockAction.SetTimer(lengthSeconds = 60),
                                        auth = NodeExecAuth(
                                            turnId = 5L,
                                            conversationId = 1L,
                                            actor = Actor.HUMAN,
                                            lane = Lane.THREAD,
                                        ),
                                    ),
                                ),
                            ),
                        )
                    }

                    "node_rpc_response" -> responseLatch.countDown()
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())

        var wsClientRef: HeyComputerWsClient? = null
        val receivedRpcs = Collections.synchronizedList(mutableListOf<Pair<String, NodeRpc>>())
        val wsClient = HeyComputerWsClient(
            scope = clientScope,
            onNodeRpcRequest = { rpcId, rpc ->
                receivedRpcs.add(rpcId to rpc)
                wsClientRef?.sendNodeRpcResponse(rpcId, NodeRpcResult.Ok)
            },
        ).also { wsClientRef = it }

        try {
            wsClient.start(wsUrl(), httpClient)
            withTimeout(5_000L) {
                wsClient.connectionState.first { it is WsConnectionState.Connected }
            }
            val sent = wsClient.sendNodePresence(
                NodePresence(
                    locked = false,
                    capabilities = NodeCapabilities(phoneClock = true, phoneDevice = true),
                ),
            )
            assertTrue(sent)
            assertTrue("Expected node_presence frame", presenceLatch.await(5, TimeUnit.SECONDS))
            assertTrue("Expected node_rpc_response frame", responseLatch.await(5, TimeUnit.SECONDS))

            assertEquals(1, receivedRpcs.size)
            assertEquals("rpc-99", receivedRpcs[0].first)
            assertTrue(receivedRpcs[0].second is NodeRpc.PhoneClock)

            val responseFrame = receivedFrames.first {
                it["op"]?.jsonPrimitive?.contentOrNull == "node_rpc_response"
            }
            assertEquals("rpc-99", responseFrame["rpc_id"]?.jsonPrimitive?.contentOrNull)
            assertEquals("ok", responseFrame["result"]!!.jsonObject["kind"]?.jsonPrimitive?.contentOrNull)
        } finally {
            wsClient.stop()
        }
    }

    @Test
    fun receivesPushEventFramesForPresentAndDismiss() = runBlocking {
        val eventsLatch = CountDownLatch(2)
        val receivedEvents = Collections.synchronizedList(mutableListOf<PushEvent>())
        val serverListener = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                webSocket.send(
                    OutboundJson.encodeToString(
                        WsServerFrame.serializer(),
                        WsServerFrame.Hello(
                            protocolVersion = 2L,
                            deviceId = "dev-push",
                            role = DeviceRole.MOBILE,
                        ),
                    ),
                )
                webSocket.send(
                    OutboundJson.encodeToString(
                        WsServerFrame.serializer(),
                        WsServerFrame.PushEventFrame(
                            event = PushEvent.Present(
                                eventId = "evt-1",
                                conversationId = 12L,
                                turnId = 34L,
                                item = NodePresentation(
                                    title = "Morning Brief",
                                    body = "All systems green",
                                    text = "All systems **green**",
                                    actions = listOf(NotificationAction(id = "reply", label = "Reply")),
                                    urgency = NodeUrgency.NORMAL,
                                    conversationId = 12L,
                                    turnId = 34L,
                                    kind = NodePresentationKind.COMPLETION,
                                    speak = false,
                                ),
                            ),
                        ),
                    ),
                )
                webSocket.send(
                    OutboundJson.encodeToString(
                        WsServerFrame.serializer(),
                        WsServerFrame.PushEventFrame(
                            event = PushEvent.Dismiss(
                                conversationId = 12L,
                                turnId = 34L,
                                reason = "viewed",
                            ),
                        ),
                    ),
                )
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
            }
        }
        server.enqueue(MockResponse.Builder().webSocketUpgrade(serverListener).build())

        val wsClient = HeyComputerWsClient(
            scope = clientScope,
            onPushEvent = { event ->
                receivedEvents.add(event)
                eventsLatch.countDown()
            },
        )
        try {
            wsClient.start(wsUrl(), httpClient)
            withTimeout(5_000L) {
                wsClient.connectionState.first { it is WsConnectionState.Connected }
            }
            assertTrue("Expected both push events", eventsLatch.await(5, TimeUnit.SECONDS))
            assertEquals(2, receivedEvents.size)

            val present = receivedEvents[0] as PushEvent.Present
            assertEquals("evt-1", present.eventId)
            assertEquals(12L, present.conversationId)
            assertEquals(34L, present.turnId)
            assertEquals("Morning Brief", present.item.title)
            assertEquals("All systems green", present.item.body)
            assertEquals("All systems **green**", present.item.text)
            assertEquals(listOf("Reply"), present.item.actions.map { it.label })
            assertEquals(NodePresentationKind.COMPLETION, present.item.kind)

            val dismiss = receivedEvents[1] as PushEvent.Dismiss
            assertEquals(12L, dismiss.conversationId)
            assertEquals(34L, dismiss.turnId)
            assertEquals("viewed", dismiss.reason)
        } finally {
            wsClient.stop()
        }
    }
}
