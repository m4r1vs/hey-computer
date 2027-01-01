package io.github.m4r1vs.heycomputer.net

import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.NodePresence
import io.github.m4r1vs.heycomputer.wire.NodeRpc
import io.github.m4r1vs.heycomputer.wire.NodeRpcResult
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import io.github.m4r1vs.heycomputer.wire.PushEvent
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.WsClientFrame
import io.github.m4r1vs.heycomputer.wire.WsServerFrame
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlin.random.Random
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.SerializationException
import okhttp3.OkHttpClient
import okhttp3.Request as OkHttpRequest
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

class DeviceRevokedException(
    message: String = "Device certificate has been revoked",
) : RuntimeException(message)

class WsServerErrorException(
    message: String,
) : RuntimeException(message)

sealed interface WsConnectionState {
    data object Disconnected : WsConnectionState
    data object Connecting : WsConnectionState
    data class Connected(val deviceId: String?, val role: DeviceRole?) : WsConnectionState
    data object Revoked : WsConnectionState
    data class Error(val message: String) : WsConnectionState
}

/** The request was sent, and its answer would have come over a connection that another one has replaced. */
class ConnectionRenewedException : IOException("The connection was renewed")

class HeyComputerWsClient(
    private val scope: CoroutineScope,
    private val onRevoked: () -> Unit = {},
    private val onConnected: () -> Unit = {},
    private val onNodeRpcRequest: (rpcId: String, rpc: NodeRpc) -> Unit = { _, _ -> },
    private val onPushEvent: (PushEvent) -> Unit = {},
    private val reconnectBaseMs: Long = 500L,
    private val reconnectMaxMs: Long = 30_000L,
    private val helloTimeoutMs: Long = 10_000L,
    private val pingIntervalMs: Long = 30_000L,
    private val seenTimeoutMs: Long = 10_000L,
) {
    private val _connectionState = MutableStateFlow<WsConnectionState>(WsConnectionState.Disconnected)
    val connectionState: StateFlow<WsConnectionState> = _connectionState.asStateFlow()

    private val reqCounter = AtomicLong(0L)
    private val inFlight = ConcurrentHashMap<String, InFlightRequest>()
    private val reconnectNudge = Channel<Unit>(Channel.CONFLATED)

    private val stateLock = Any()
    private var running: Boolean = false
    private var revoked: Boolean = false
    private var activeUrl: String? = null
    private var activeClient: OkHttpClient? = null
    private var currentSocket: WebSocket? = null
    private var currentGeneration: Long = 0L
    private var helloReceived: Boolean = false
    private var backoffMs: Long = reconnectBaseMs
    private var loopJob: Job? = null
    private var pingJob: Job? = null

    /** One at a time, so that what has gathered without a connection does not go to an older server at once. */
    private val seenMutex = Mutex()

    /** The connection to a server that does not know [Request.TurnSeen]. */
    private var unawareSocket: WebSocket? = null

    private class InFlightRequest(
        val reqId: String,
        val channel: Channel<Reply>,
        val cancelOnFlowClose: Boolean,
        @Volatile var sentOnSocket: Boolean = false,
    )

    fun start(wsUrl: String, client: OkHttpClient) {
        val jobToStart: Job
        val oldJob: Job?
        val oldPing: Job?
        val oldSocket: WebSocket?
        synchronized(stateLock) {
            if (running && !revoked && activeUrl == wsUrl && activeClient === client) {
                return
            }
            oldJob = loopJob
            oldPing = pingJob
            oldSocket = currentSocket
            currentSocket = null
            helloReceived = false
            revoked = false
            running = true
            // Their answers would have come over the old connection.
            failAllInFlight(ConnectionRenewedException(), onlySent = true)
            activeUrl = wsUrl
            activeClient = client
            backoffMs = reconnectBaseMs
            val gen = ++currentGeneration
            _connectionState.value = WsConnectionState.Connecting
            jobToStart = scope.launch { runConnectionLoop(gen, wsUrl, client) }
            loopJob = jobToStart
        }
        oldPing?.cancel()
        oldJob?.cancel()
        oldSocket?.close(CLOSE_NORMAL, "Reconnecting")
    }

    fun reconnectWith(wsUrl: String, client: OkHttpClient) {
        val oldJob: Job?
        val oldPing: Job?
        val oldSocket: WebSocket?
        synchronized(stateLock) {
            oldJob = loopJob
            oldPing = pingJob
            oldSocket = currentSocket
            currentSocket = null
            helloReceived = false
            revoked = false
            running = true
            // Their answers would have come over the old connection.
            failAllInFlight(ConnectionRenewedException(), onlySent = true)
            activeUrl = wsUrl
            activeClient = client
            backoffMs = reconnectBaseMs
            val gen = ++currentGeneration
            _connectionState.value = WsConnectionState.Connecting
            loopJob = scope.launch { runConnectionLoop(gen, wsUrl, client) }
        }
        oldPing?.cancel()
        oldJob?.cancel()
        oldSocket?.close(CLOSE_NORMAL, "Credential rotation")
    }

    fun stop() {
        val oldJob: Job?
        val oldPing: Job?
        val oldSocket: WebSocket?
        synchronized(stateLock) {
            running = false
            currentGeneration++
            helloReceived = false
            oldJob = loopJob
            oldPing = pingJob
            oldSocket = currentSocket
            loopJob = null
            pingJob = null
            currentSocket = null
            activeUrl = null
            activeClient = null
            if (!revoked) {
                _connectionState.value = WsConnectionState.Disconnected
            }
        }
        oldPing?.cancel()
        oldJob?.cancel()
        oldSocket?.close(CLOSE_NORMAL, "Client stopped")
        failAllInFlight(CancellationException("WebSocket client stopped"), onlySent = false)
    }

    fun sendRequest(
        request: Request,
        cancelOnFlowClose: Boolean = true,
    ): Flow<Reply> = flow {
        val reqId = "r-${reqCounter.incrementAndGet()}"
        val entry = InFlightRequest(
            reqId = reqId,
            channel = Channel(Channel.UNLIMITED),
            cancelOnFlowClose = cancelOnFlowClose,
        )

        synchronized(stateLock) {
            if (revoked) {
                throw DeviceRevokedException()
            }
            if (!running) {
                throw IllegalStateException("WebSocket client is not started")
            }
            if (inFlight.size >= MAX_IN_FLIGHT) {
                throw IllegalStateException("Maximum concurrent requests exceeded ($MAX_IN_FLIGHT)")
            }
            inFlight[reqId] = entry
        }

        try {
            val readyState = _connectionState.first { state ->
                state is WsConnectionState.Connected ||
                    state is WsConnectionState.Revoked ||
                    state is WsConnectionState.Disconnected
            }
            when (readyState) {
                is WsConnectionState.Revoked -> throw DeviceRevokedException()
                is WsConnectionState.Disconnected -> throw IllegalStateException("WebSocket client stopped")
                is WsConnectionState.Connected -> Unit
                else -> error("Unexpected state: $readyState")
            }

            val socketToSend = synchronized(stateLock) {
                if (revoked) throw DeviceRevokedException()
                if (!running) throw IllegalStateException("WebSocket client stopped")
                if (!helloReceived) {
                    throw IOException("WebSocket handshake not ready")
                }
                currentSocket ?: throw IOException("WebSocket is not connected")
            }

            val encoded = OutboundJson.encodeToString(
                WsClientFrame.serializer(),
                WsClientFrame.RequestFrame(reqId = reqId, request = request),
            )
            entry.sentOnSocket = true
            val queued = socketToSend.send(encoded)
            if (!queued) {
                entry.sentOnSocket = false
                throw IOException("Failed to enqueue WebSocket request frame")
            }

            for (reply in entry.channel) {
                emit(reply)
            }
        } finally {
            val stillInFlight = inFlight.remove(reqId)
            if (stillInFlight != null) {
                stillInFlight.channel.close()
                if (cancelOnFlowClose && stillInFlight.sentOnSocket) {
                    sendCancelFrame(reqId)
                }
            }
        }
    }

    /**
     * Tells the server that a person has [turnId] in front of them, and with it all before it in its conversation.
     * It may get lost: then the turn keeps its mark and loses it where it is opened next.
     *
     * A server from before this request cannot read its frame, and says so without the id of the request. Nobody
     * would take it off the list of those that wait for an answer, until there is no room left for any other.
     */
    suspend fun tellSeen(turnId: Long) {
        seenMutex.withLock {
            val state = _connectionState.first { it !is WsConnectionState.Connecting && it !is WsConnectionState.Error }
            if (state !is WsConnectionState.Connected) return
            val socket = synchronized(stateLock) { currentSocket.takeIf { it !== unawareSocket } } ?: return
            val isOver = withTimeoutOrNull(seenTimeoutMs) {
                try {
                    sendRequest(Request.TurnSeen(id = turnId)).firstOrNull()
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // Refused, or the connection was lost.
                }
                true
            }
            if (isOver == null) synchronized(stateLock) { if (currentSocket === socket) unawareSocket = socket }
        }
    }

    private suspend fun runConnectionLoop(
        generation: Long,
        wsUrl: String,
        client: OkHttpClient,
    ) {
        while (scope.isActive && isGenerationActive(generation)) {
            synchronized(stateLock) {
                if (currentGeneration != generation || !running || revoked) return
                helloReceived = false
                _connectionState.value = WsConnectionState.Connecting
            }

            val helloDeferred = CompletableDeferred<WsServerFrame.Hello>()
            val disconnectedDeferred = CompletableDeferred<Throwable?>()

            val httpRequest = try {
                OkHttpRequest.Builder().url(wsUrl).build()
            } catch (e: IllegalArgumentException) {
                if (isGenerationActive(generation)) {
                    _connectionState.value = WsConnectionState.Error("Invalid WebSocket URL: ${e.message}")
                }
                return
            }

            val listener = object : WebSocketListener() {
                override fun onMessage(webSocket: WebSocket, text: String) {
                    if (!isGenerationActive(generation)) return
                    handleInboundFrame(generation, text, helloDeferred)
                }

                override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                    if (code == CLOSE_REVOKED) {
                        webSocket.close(code, reason)
                        handleRevoked(generation, reason.ifBlank { "Device revoked (4403)" })
                        disconnectedDeferred.complete(DeviceRevokedException(reason.ifBlank { "Device revoked (4403)" }))
                        return
                    }
                    webSocket.close(code, reason)
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    if (code == CLOSE_REVOKED) {
                        handleRevoked(generation, reason.ifBlank { "Device revoked (4403)" })
                        disconnectedDeferred.complete(DeviceRevokedException(reason.ifBlank { "Device revoked (4403)" }))
                        return
                    }
                    if (!isGenerationActive(generation)) {
                        disconnectedDeferred.complete(null)
                        return
                    }
                    disconnectedDeferred.complete(
                        IOException("WebSocket closed ($code${if (reason.isBlank()) "" else ": $reason"})"),
                    )
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    if (response?.code == 403) {
                        handleRevoked(generation, "Device revoked (HTTP 403)")
                        disconnectedDeferred.complete(DeviceRevokedException("Device revoked (HTTP 403)"))
                        return
                    }
                    if (!isGenerationActive(generation)) {
                        disconnectedDeferred.complete(null)
                        return
                    }
                    disconnectedDeferred.complete(t)
                }
            }

            val socket = client.newWebSocket(httpRequest, listener)
            synchronized(stateLock) {
                if (currentGeneration != generation || !running || revoked) {
                    socket.close(CLOSE_NORMAL, "Superseded")
                    return
                }
                currentSocket = socket
            }

            val hello = try {
                withTimeoutOrNull(helloTimeoutMs) {
                    val outcome = CompletableDeferred<WsServerFrame.Hello?>()
                    val helloWatcher = scope.launch {
                        try {
                            outcome.complete(helloDeferred.await())
                        } catch (_: CancellationException) {
                            outcome.complete(null)
                        }
                    }
                    val disconnectWatcher = scope.launch {
                        disconnectedDeferred.await()
                        outcome.complete(null)
                    }
                    try {
                        outcome.await()
                    } finally {
                        helloWatcher.cancel()
                        disconnectWatcher.cancel()
                    }
                }
            } catch (e: CancellationException) {
                socket.close(CLOSE_NORMAL, "Cancelled")
                throw e
            }

            if (!isGenerationActive(generation)) {
                socket.close(CLOSE_NORMAL, "Superseded")
                return
            }

            if (hello == null) {
                val failure = if (disconnectedDeferred.isCompleted) {
                    disconnectedDeferred.await()
                } else {
                    IOException("Timed out waiting for server hello")
                }
                if (failure is DeviceRevokedException) {
                    return
                }
                socket.close(CLOSE_NORMAL, "Handshake failed")
                clearCurrentSocket(generation, socket)
                failAllInFlight(
                    failure ?: IOException("WebSocket handshake failed"),
                    onlySent = true,
                )
                setErrorAndBackoff(generation, failure?.message ?: "Handshake failed")
                continue
            }

            if (hello.protocolVersion < MIN_PROTOCOL_VERSION) {
                val msg = "Unsupported server protocol version: ${hello.protocolVersion}"
                socket.close(CLOSE_NORMAL, msg)
                clearCurrentSocket(generation, socket)
                failAllInFlight(IOException(msg), onlySent = true)
                setErrorAndBackoff(generation, msg)
                continue
            }

            val ping = synchronized(stateLock) {
                if (currentGeneration != generation || !running || revoked) null
                else {
                    helloReceived = true
                    backoffMs = reconnectBaseMs
                    _connectionState.value = WsConnectionState.Connected(
                        deviceId = hello.deviceId,
                        role = hello.role,
                    )
                    pingJob?.cancel()
                    scope.launch { runPingLoop(generation, socket) }.also { pingJob = it }
                }
            }
            if (ping == null) {
                socket.close(CLOSE_NORMAL, "Superseded")
                return
            }

            onConnected()

            val disconnectCause = try {
                disconnectedDeferred.await()
            } catch (e: CancellationException) {
                ping.cancel()
                socket.close(CLOSE_NORMAL, "Cancelled")
                throw e
            }

            ping.cancel()
            clearCurrentSocket(generation, socket)

            if (disconnectCause is DeviceRevokedException || !isGenerationActive(generation)) {
                return
            }

            failAllInFlight(
                disconnectCause ?: IOException("WebSocket disconnected"),
                onlySent = true,
            )
            setErrorAndBackoff(generation, disconnectCause?.message ?: "Disconnected")
        }
    }

    private suspend fun runPingLoop(generation: Long, socket: WebSocket) {
        while (scope.isActive && isGenerationActive(generation)) {
            delay(pingIntervalMs)
            if (!isGenerationActive(generation)) return
            val encoded = OutboundJson.encodeToString(
                WsClientFrame.serializer(),
                WsClientFrame.Ping(tsMs = System.currentTimeMillis()),
            )
            if (!socket.send(encoded)) {
                return
            }
        }
    }

    private fun handleInboundFrame(
        generation: Long,
        text: String,
        helloDeferred: CompletableDeferred<WsServerFrame.Hello>,
    ) {
        if (!isGenerationActive(generation)) return
        val frame = try {
            InboundJson.decodeFromString(WsServerFrame.serializer(), text)
        } catch (_: SerializationException) {
            return
        } catch (_: IllegalArgumentException) {
            return
        }

        when (frame) {
            is WsServerFrame.Hello -> helloDeferred.complete(frame)
            is WsServerFrame.ReplyFrame -> {
                inFlight[frame.reqId]?.channel?.trySend(frame.reply)
            }

            is WsServerFrame.Done -> {
                inFlight.remove(frame.reqId)?.channel?.close()
            }

            is WsServerFrame.Pong -> Unit

            is WsServerFrame.Error -> {
                val targetReqId = frame.reqId
                if (targetReqId != null) {
                    inFlight.remove(targetReqId)?.channel?.close(WsServerErrorException(frame.message))
                }
            }

            is WsServerFrame.NodeRpcRequestFrame -> {
                onNodeRpcRequest(frame.rpcId, frame.rpc)
            }

            is WsServerFrame.PushEventFrame -> {
                onPushEvent(frame.event)
            }

            is WsServerFrame.Unknown -> Unit
        }
    }

    private fun handleRevoked(generation: Long, message: String) {
        val shouldNotify: Boolean
        val oldPing: Job?
        val oldSocket: WebSocket?
        synchronized(stateLock) {
            if (currentGeneration != generation || revoked) {
                return
            }
            shouldNotify = !revoked
            revoked = true
            running = false
            helloReceived = false
            currentGeneration++
            oldPing = pingJob
            oldSocket = currentSocket
            pingJob = null
            currentSocket = null
            loopJob = null
            _connectionState.value = WsConnectionState.Revoked
        }
        oldPing?.cancel()
        oldSocket?.close(CLOSE_REVOKED, message)
        failAllInFlight(DeviceRevokedException(message), onlySent = false)
        if (shouldNotify) {
            onRevoked()
        }
    }

    fun nudgeReconnect() {
        val shouldNudge = synchronized(stateLock) {
            running && !revoked
        }
        if (shouldNudge) {
            reconnectNudge.trySend(Unit)
        }
    }

    private suspend fun setErrorAndBackoff(generation: Long, message: String) {
        val waitMs = synchronized(stateLock) {
            if (currentGeneration != generation || !running || revoked) return
            _connectionState.value = WsConnectionState.Error(message)
            val current = backoffMs
            val jitter = (current * Random.nextDouble(0.0, 0.25)).toLong()
            backoffMs = (current * 2L).coerceAtMost(reconnectMaxMs)
            current + jitter
        }
        withTimeoutOrNull(waitMs) {
            reconnectNudge.receive()
        }
    }

    private fun clearCurrentSocket(generation: Long, socket: WebSocket) {
        synchronized(stateLock) {
            if (currentGeneration == generation && currentSocket === socket) {
                currentSocket = null
                helloReceived = false
            }
        }
    }

    private fun failAllInFlight(cause: Throwable, onlySent: Boolean) {
        val snapshot = inFlight.entries.toList()
        for ((key, entry) in snapshot) {
            if (!onlySent || entry.sentOnSocket) {
                if (inFlight.remove(key, entry)) {
                    entry.channel.close(cause)
                }
            }
        }
    }

    fun sendNodePresence(presence: NodePresence): Boolean {
        val socket = synchronized(stateLock) {
            if (!helloReceived || revoked || !running) null else currentSocket
        } ?: return false
        val encoded = OutboundJson.encodeToString(
            WsClientFrame.serializer(),
            WsClientFrame.NodePresenceFrame(presence = presence),
        )
        return socket.send(encoded)
    }

    fun sendNodeRpcResponse(rpcId: String, result: NodeRpcResult): Boolean {
        val socket = synchronized(stateLock) {
            if (!helloReceived || revoked || !running) null else currentSocket
        } ?: return false
        val encoded = OutboundJson.encodeToString(
            WsClientFrame.serializer(),
            WsClientFrame.NodeRpcResponseFrame(rpcId = rpcId, result = result),
        )
        return socket.send(encoded)
    }

    private fun sendCancelFrame(reqId: String) {
        val socket = synchronized(stateLock) {
            if (!helloReceived || revoked || !running) null else currentSocket
        } ?: return
        val encoded = OutboundJson.encodeToString(
            WsClientFrame.serializer(),
            WsClientFrame.CancelRequest(reqId = reqId),
        )
        socket.send(encoded)
    }

    private fun isGenerationActive(generation: Long): Boolean =
        synchronized(stateLock) {
            currentGeneration == generation && running && !revoked
        }

    private companion object {
        const val MIN_PROTOCOL_VERSION = 2L
        const val MAX_IN_FLIGHT = 32
        const val CLOSE_NORMAL = 1000
        const val CLOSE_REVOKED = 4403
    }
}
