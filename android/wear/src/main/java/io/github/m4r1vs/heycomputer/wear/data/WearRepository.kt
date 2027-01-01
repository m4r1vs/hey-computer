package io.github.m4r1vs.heycomputer.wear.data

import io.github.m4r1vs.heycomputer.crypto.MtlsKeyProvider
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.EnrollmentStore
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.net.ApiResult
import io.github.m4r1vs.heycomputer.net.DeviceRevokedException
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wear.text.MarkdownDetector
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.EnrollRequest
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.NodeCapabilities
import io.github.m4r1vs.heycomputer.wire.NodePresence
import io.github.m4r1vs.heycomputer.wire.OriginContext
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.StatusNote
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

data class WearTurnSnapshot(
    val turnId: Long? = null,
    val conversationId: Long? = null,
    val promptText: String,
    val progressStatus: String? = null,
    val statusNotes: List<StatusNote> = emptyList(),
    val streamedText: String = "",
    val pendingQuestion: PendingQuestion? = null,
    val isStreaming: Boolean = true,
    val isCompleted: Boolean = false,
    val failReason: FailReason? = null,
    val errorMessage: String? = null,
    val isRevoked: Boolean = false,
    val startedAtMs: Long = System.currentTimeMillis(),
) {
    val isLive: Boolean
        get() = isStreaming || pendingQuestion != null

    /** Somebody stopped it, which is no failure. */
    val isStopped: Boolean
        get() = failReason == FailReason.CANCELLED

    /**
     * The turn whose end a person sees on this screen. Not one whose answer is only offered to the phone, which
     * tells the server itself, and not one that may still run because only the view of it was lost.
     */
    val seenTurnId: Long?
        get() = turnId?.takeIf {
            !isLive && if (isCompleted) !MarkdownDetector.requiresPhoneHandoff(streamedText) else failReason != null
        }
}

class WearRepository(
    private val applicationScope: CoroutineScope,
    private val store: EnrollmentStore,
    private val keyProvider: MtlsKeyProvider,
    private val httpClientProvider: HttpClientProvider,
    private val enrollmentApi: EnrollmentApi,
    private val wsClient: HeyComputerWsClient,
    private val hasNotificationPermission: () -> Boolean,
    private val deviceModel: String = "Wear OS",
    private val nowMs: () -> Long = System::currentTimeMillis,
) {
    val enrollmentState: StateFlow<EnrollmentState> = store.state
    val connectionState: StateFlow<WsConnectionState> = wsClient.connectionState

    private val _activeTurn = MutableStateFlow<WearTurnSnapshot?>(null)
    val activeTurn: StateFlow<WearTurnSnapshot?> = _activeTurn.asStateFlow()

    private val renewMutex = Mutex()
    private var nextRenewAllowedAtMs: Long = 0L
    private var activeTurnJob: Job? = null

    init {
        applicationScope.launch {
            store.state.collect { state ->
                if (state.isEnrolled) {
                    val wsUrl = UrlNormalizer.deriveWsUrl(state.apiBaseUrl)
                    val client = try {
                        httpClientProvider.mtlsClientFor(state.activeKeyAlias, state.certPem)
                    } catch (_: Exception) {
                        null
                    }
                    if (client != null) {
                        wsClient.start(wsUrl, client)
                    } else {
                        wsClient.stop()
                    }
                } else {
                    wsClient.stop()
                }
            }
        }
    }

    fun publishPresenceNow() {
        val state = store.state.value
        if (!state.isEnrolled) return
        wsClient.sendNodePresence(
            NodePresence(
                locked = false,
                idleSecs = 0L,
                capabilities = NodeCapabilities(
                    phoneNotify = hasNotificationPermission(),
                ),
            ),
        )
    }

    fun startAsk(
        text: String,
        source: InputSource = InputSource.VOICE,
        replyToTurnId: Long? = null,
        forceNew: Boolean = replyToTurnId == null,
    ) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        activeTurnJob?.cancel()
        val currentEnrollment = store.state.value
        _activeTurn.value = WearTurnSnapshot(
            promptText = trimmed,
            isStreaming = true,
            startedAtMs = nowMs(),
        )

        val request = Request.Ask(
            text = trimmed,
            new = forceNew,
            source = source,
            replyTo = replyToTurnId,
            stream = true,
            origin = OriginContext(
                deviceId = currentEnrollment.deviceId.ifBlank { null },
                platform = PLATFORM,
            ),
        )

        activeTurnJob = applicationScope.launch {
            try {
                wsClient.sendRequest(request, cancelOnFlowClose = false).collect { reply ->
                    applyTurnReply(reply)
                }
            } catch (e: DeviceRevokedException) {
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        isRevoked = true,
                        errorMessage = e.message,
                    )
                }
                handleRevocation()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        errorMessage = e.message ?: "Request failed",
                    )
                }
            }
        }
    }

    fun attachToConversation(conversationId: Long, fallbackTitle: String = "") {
        activeTurnJob?.cancel()
        _activeTurn.value = WearTurnSnapshot(
            conversationId = conversationId,
            promptText = fallbackTitle,
            isStreaming = true,
            startedAtMs = nowMs(),
        )

        activeTurnJob = applicationScope.launch {
            try {
                wsClient.sendRequest(
                    Request.Attach(conversationId = conversationId),
                    cancelOnFlowClose = true,
                ).collect { reply ->
                    when (reply) {
                        is Reply.ThreadSnapshot -> {
                            _activeTurn.value = WearTurnSnapshot(
                                turnId = reply.turnId,
                                conversationId = reply.conversationId,
                                promptText = reply.request.ifBlank { fallbackTitle },
                                progressStatus = reply.progress,
                                statusNotes = reply.statusNotes,
                                streamedText = reply.textSoFar,
                                pendingQuestion = reply.pendingQuestion,
                                isStreaming = true,
                                isCompleted = false,
                            )
                        }

                        else -> applyTurnReply(reply)
                    }
                }
                _activeTurn.update { current ->
                    if (current?.isStreaming == true) {
                        current.copy(
                            isStreaming = false,
                            errorMessage = "Live connection ended.",
                        )
                    } else {
                        current
                    }
                }
            } catch (e: DeviceRevokedException) {
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        isRevoked = true,
                        errorMessage = e.message,
                    )
                }
                handleRevocation()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        errorMessage = e.message ?: "Failed to attach to conversation",
                    )
                }
            }
        }
    }

    fun showNotificationResult(
        conversationId: Long?,
        turnId: Long?,
        title: String,
        body: String,
    ) {
        activeTurnJob?.cancel()
        activeTurnJob = null
        _activeTurn.value = WearTurnSnapshot(
            turnId = turnId,
            conversationId = conversationId,
            promptText = title,
            streamedText = body,
            isStreaming = false,
            isCompleted = true,
            startedAtMs = nowMs(),
        )
    }

    suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> =
        try {
            val reply = wsClient.sendRequest(
                Request.AnswerQuestion(conversationId = conversationId, answer = answer),
            ).firstOrNull()
            when (reply) {
                is Reply.Ok -> {
                    _activeTurn.update { current ->
                        if (current != null && current.conversationId == conversationId) {
                            current.copy(pendingQuestion = null)
                        } else {
                            current
                        }
                    }
                    Result.success(Unit)
                }

                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                null -> Result.failure(IOException("No reply received for answer_question"))
                else -> Result.success(Unit)
            }
        } catch (e: DeviceRevokedException) {
            handleRevocation()
            Result.failure(e)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            Result.failure(e)
        }

    suspend fun cancelTurn(turnId: Long): Result<Unit> =
        try {
            val reply = wsClient.sendRequest(
                Request.Cancel(id = turnId),
            ).firstOrNull()
            when (reply) {
                is Reply.Cancelled, is Reply.Ok -> {
                    _activeTurn.update { current ->
                        if (current != null && (current.turnId == null || current.turnId == turnId)) {
                            current.copy(
                                isStreaming = false,
                                failReason = FailReason.CANCELLED,
                            )
                        } else {
                            current
                        }
                    }
                    Result.success(Unit)
                }

                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                null -> Result.failure(IOException("No reply received for cancel"))
                else -> Result.success(Unit)
            }
        } catch (e: DeviceRevokedException) {
            handleRevocation()
            Result.failure(e)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            Result.failure(e)
        }

    /** A person has [turnId] in front of them, and with it all before it in its conversation. Nobody waits for it. */
    fun markSeen(turnId: Long) {
        applicationScope.launch {
            try {
                // An older server refuses it, and then there is no mark either.
                wsClient.sendRequest(Request.TurnSeen(id = turnId)).firstOrNull()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                // It keeps its mark and loses it where it is opened next.
            }
        }
    }

    fun clearActiveTurn() {
        activeTurnJob?.cancel()
        activeTurnJob = null
        _activeTurn.value = null
    }

    suspend fun enroll(
        dashboardUrl: String,
        apiUrl: String,
        token: String,
    ): Result<DeviceRecord> {
        val normDash = UrlNormalizer.normalizeBaseUrl(dashboardUrl)
            .getOrElse { return Result.failure(it) }
        val normApi = UrlNormalizer.normalizeBaseUrl(apiUrl.ifBlank { UrlNormalizer.suggestApiUrl(normDash) })
            .getOrElse { return Result.failure(it) }
        val trimmedToken = token.trim()
        if (trimmedToken.isEmpty()) {
            return Result.failure(IllegalArgumentException("Enrollment token cannot be empty"))
        }
        return renewMutex.withLock { enrollWithNewKey(normDash, normApi, trimmedToken) }
    }

    private suspend fun enrollWithNewKey(
        dashboardUrl: String,
        apiUrl: String,
        token: String,
    ): Result<DeviceRecord> {
        val staging = try {
            keyProvider.generateStagingKeyPair()
        } catch (e: Throwable) {
            return Result.failure(e)
        }

        var saved = false
        try {
            val csrPem = keyProvider.buildCsrPem(staging.alias)
            val response = enrollmentApi.enroll(
                dashboardBaseUrl = dashboardUrl,
                request = EnrollRequest(
                    token = token,
                    csrPem = csrPem,
                    platform = PLATFORM,
                ),
            ).getOrElse { return Result.failure(it) }

            val client = httpClientProvider.mtlsClientFor(staging.alias, response.certPem)
            val record = when (val whoami = enrollmentApi.whoami(apiUrl, client)) {
                is ApiResult.Success -> whoami.value
                is ApiResult.Revoked -> return enrollmentNotConfirmed(apiUrl, whoami.message)
                is ApiResult.Unauthorized -> return enrollmentNotConfirmed(apiUrl, whoami.message)
                is ApiResult.Failure -> return enrollmentNotConfirmed(apiUrl, whoami.message)
            }

            withContext(NonCancellable) {
                val previousAlias = store.state.value.activeKeyAlias
                store.saveEnrollment(
                    dashboardBaseUrl = dashboardUrl,
                    apiBaseUrl = apiUrl,
                    deviceId = response.deviceId,
                    deviceName = record.name.ifBlank { deviceModel },
                    activeKeyAlias = staging.alias,
                    certPem = response.certPem,
                    caCertPem = response.caCertPem,
                    caFingerprint = response.caFingerprint,
                    expiresAtMs = response.expiresAtMs,
                )
                saved = true
                clearActiveTurn()
                wsClient.stop()
                wsClient.reconnectWith(UrlNormalizer.deriveWsUrl(apiUrl), client)
                if (previousAlias.isNotBlank()) {
                    httpClientProvider.evictMtlsClient(previousAlias)
                    safeDeleteKey(previousAlias)
                }
                nextRenewAllowedAtMs = 0L
            }
            return Result.success(record)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            return Result.failure(e)
        } finally {
            if (!saved) {
                httpClientProvider.evictMtlsClient(staging.alias)
                safeDeleteKey(staging.alias)
            }
        }
    }

    private fun enrollmentNotConfirmed(apiUrl: String, message: String): Result<DeviceRecord> =
        Result.failure(
            IOException("$apiUrl did not confirm the enrollment ($message). The token is used up; create a new one."),
        )

    suspend fun renewCertificateIfNeeded(force: Boolean = false): Result<Unit> =
        renewMutex.withLock {
            val state = store.state.value
            if (!state.isEnrolled) {
                return@withLock Result.success(Unit)
            }
            val now = nowMs()
            if (!force) {
                if (now < nextRenewAllowedAtMs) {
                    return@withLock Result.success(Unit)
                }
                if (state.expiresAtMs > 0L && (state.expiresAtMs - now) > RENEWAL_WINDOW_MS) {
                    return@withLock Result.success(Unit)
                }
            }

            val currentClient = try {
                httpClientProvider.mtlsClientFor(state.activeKeyAlias, state.certPem)
            } catch (e: Throwable) {
                nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                return@withLock Result.failure(e)
            }

            val staging = try {
                keyProvider.generateStagingKeyPair()
            } catch (e: Throwable) {
                nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                return@withLock Result.failure(e)
            }

            try {
                val csrPem = keyProvider.buildCsrPem(
                    alias = staging.alias,
                    commonName = state.deviceId.ifBlank { "pending" },
                )
                when (val result = enrollmentApi.renewCert(state.apiBaseUrl, currentClient, csrPem)) {
                    is ApiResult.Success -> {
                        val response = result.value
                        val oldAlias = state.activeKeyAlias
                        store.updateRotatedCert(staging.alias, response)
                        httpClientProvider.evictMtlsClient(oldAlias)
                        val newClient = httpClientProvider.mtlsClientFor(staging.alias, response.certPem)
                        wsClient.reconnectWith(UrlNormalizer.deriveWsUrl(state.apiBaseUrl), newClient)
                        if (oldAlias.isNotBlank() && oldAlias != staging.alias) {
                            safeDeleteKey(oldAlias)
                        }
                        nextRenewAllowedAtMs = if (
                            response.expiresAtMs > 0L &&
                            (response.expiresAtMs - now) <= RENEWAL_WINDOW_MS
                        ) {
                            now + RENEW_NO_PROGRESS_COOLDOWN_MS
                        } else {
                            0L
                        }
                        Result.success(Unit)
                    }

                    is ApiResult.Revoked -> {
                        safeDeleteKey(staging.alias)
                        handleRevocation()
                        Result.failure(DeviceRevokedException(result.message))
                    }

                    is ApiResult.Unauthorized -> {
                        safeDeleteKey(staging.alias)
                        nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                        Result.failure(IOException(result.message))
                    }

                    is ApiResult.Failure -> {
                        safeDeleteKey(staging.alias)
                        nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                        Result.failure(IOException(result.message))
                    }
                }
            } catch (e: CancellationException) {
                safeDeleteKey(staging.alias)
                throw e
            } catch (e: Throwable) {
                safeDeleteKey(staging.alias)
                nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                Result.failure(e)
            }
        }

    suspend fun unenroll() {
        val currentAlias = store.state.value.activeKeyAlias
        clearActiveTurn()
        wsClient.stop()
        if (currentAlias.isNotBlank()) {
            httpClientProvider.evictMtlsClient(currentAlias)
            safeDeleteKey(currentAlias)
        }
        nextRenewAllowedAtMs = 0L
        store.clearEnrollment()
    }

    private fun applyTurnReply(reply: Reply) {
        _activeTurn.update { current ->
            if (current == null) return@update null
            when (reply) {
                is Reply.Accepted -> current.copy(turnId = reply.id)

                is Reply.Progress -> current.copy(
                    turnId = reply.id,
                    progressStatus = reply.status,
                )

                is Reply.StatusNoteReply -> current.copy(
                    turnId = reply.id,
                    statusNotes = current.statusNotes + reply.note,
                )

                is Reply.Chunk -> current.copy(
                    turnId = reply.id,
                    streamedText = current.streamedText + reply.text,
                )

                is Reply.Reset -> current.copy(
                    turnId = reply.id,
                    streamedText = "",
                )

                is Reply.Question -> current.copy(
                    turnId = reply.id,
                    conversationId = reply.conversationId,
                    pendingQuestion = reply.question,
                )

                is Reply.QuestionCleared -> current.copy(
                    turnId = reply.id,
                    conversationId = reply.conversationId,
                    pendingQuestion = null,
                )

                is Reply.Answer -> current.copy(
                    turnId = reply.id,
                    conversationId = reply.conversationId ?: current.conversationId,
                    streamedText = reply.text,
                    statusNotes = if (reply.statusNotes.isNotEmpty()) reply.statusNotes else current.statusNotes,
                    pendingQuestion = null,
                    isStreaming = false,
                    isCompleted = true,
                )

                is Reply.Failed -> current.copy(
                    turnId = reply.id,
                    isStreaming = false,
                    isCompleted = false,
                    failReason = reply.reason,
                    errorMessage = reply.message,
                )

                is Reply.Cancelled -> current.copy(
                    turnId = reply.id ?: current.turnId,
                    isStreaming = false,
                    failReason = FailReason.CANCELLED,
                )

                is Reply.Error -> current.copy(
                    isStreaming = false,
                    errorMessage = reply.message,
                )

                else -> current
            }
        }
    }

    private suspend fun handleRevocation() {
        _activeTurn.update { current ->
            current?.copy(isStreaming = false, isRevoked = true)
        }
        store.markRevoked()
        wsClient.stop()
    }

    private fun safeDeleteKey(alias: String) {
        try {
            keyProvider.deleteKey(alias)
        } catch (_: Throwable) {
        }
    }

    private companion object {
        const val PLATFORM = "android-wear"
        const val RENEWAL_WINDOW_MS = 14L * 86_400_000L
        const val RENEW_FAILURE_COOLDOWN_MS = 5_000L
        const val RENEW_NO_PROGRESS_COOLDOWN_MS = 3_600_000L
    }
}
