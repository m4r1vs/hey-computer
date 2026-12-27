package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.net.WsConnectionState
import java.io.IOException
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Answers what [conversationId] is asked at this moment, or not at all.
 *
 * A request waits for the connection for as long as it takes. An answer must not: the server takes it for whatever
 * is asked when it arrives, and by then that can be another question.
 */
internal suspend fun HeyComputerBackend.answerNow(conversationId: Long, answer: String): Result<Unit> {
    val ready = withTimeoutOrNull(ANSWER_CONNECTION_MS) {
        connectionState.first { it is WsConnectionState.Connected || it is WsConnectionState.Revoked }
    }
    if (ready == null) return Result.failure(IOException("No connection, so the answer was not sent"))
    return answerQuestion(conversationId, answer)
}

/** Enough for a connection that only blinks. */
private const val ANSWER_CONNECTION_MS = 2_000L

internal val HeyComputerBackend.isConnected: Boolean get() = connectionState.value is WsConnectionState.Connected
