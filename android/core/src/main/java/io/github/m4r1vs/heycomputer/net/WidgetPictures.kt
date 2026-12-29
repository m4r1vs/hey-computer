package io.github.m4r1vs.heycomputer.net

import io.github.m4r1vs.heycomputer.wire.InboundJson
import io.github.m4r1vs.heycomputer.wire.OutboundJson
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.ReplySerializer
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.RequestSerializer
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.json.decodeFromStream
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request as HttpRequest
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okio.Buffer
import okio.ForwardingSource
import okio.Source
import okio.buffer

/**
 * Asks the daemon for the picture of a card. Not over the WebSocket: a photo in one of its frames would hold up the
 * answer that is being written.
 */
class WidgetPictures(
    private val loading: CoroutineDispatcher = Dispatchers.IO,
    /** After so long without a byte the line is dead. The daemon only has to read a file before the first one. */
    private val silenceMs: Long = 30_000,
) {
    /**
     * Null if nothing came that is an answer to it, whatever the reason. [client] has the certificate of the device. It
     * can throw: the key can be gone, or just be renewed.
     */
    suspend fun ask(apiBaseUrl: String, client: () -> OkHttpClient, request: Request.WidgetPicture): Reply.WidgetPicture? =
        withContext(loading) {
            try {
                val body = OutboundJson.encodeToString(RequestSerializer, request).toRequestBody(JSON)
                val http = HttpRequest.Builder().url("${apiBaseUrl.trimEnd('/')}/v1/rpc").post(body).build()
                fetch(client(), http) as? Reply.WidgetPicture
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                null
            } catch (_: OutOfMemoryError) {
                null
            }
        }

    /** Whoever waited can be gone long before a photo is here, so that ends the call. */
    private suspend fun fetch(client: OkHttpClient, request: HttpRequest): Reply? = suspendCancellableCoroutine { waiting ->
        // It has no read timeout, for the WebSocket's sake. The new one shares its connections.
        val call = client.newBuilder().readTimeout(silenceMs, TimeUnit.MILLISECONDS).build().newCall(request)
        call.timeout().timeout(TIMEOUT_SECONDS, TimeUnit.SECONDS)
        waiting.invokeOnCancellation { call.cancel() }
        waiting.resumeWith(runCatching { call.execute().use(::replyOf) })
    }

    /** Read as it comes, so that a photo is not here as bytes, as text and as a string at once. */
    @OptIn(ExperimentalSerializationApi::class)
    private fun replyOf(response: Response): Reply? {
        if (!response.isSuccessful) return null
        return InboundJson.decodeFromStream(ReplySerializer, Limited(response.body.source()).buffer().inputStream())
    }

    private class Limited(source: Source) : ForwardingSource(source) {
        private var left = MAX_BYTES

        override fun read(sink: Buffer, byteCount: Long): Long {
            val read = super.read(sink, byteCount)
            left -= read
            if (left < 0) throw IOException("the reply is too long")
            return read
        }
    }

    private companion object {
        const val TIMEOUT_SECONDS = 150L

        /** The daemon sends at most 10 MiB, which base64 makes a third larger. */
        const val MAX_BYTES = 15L * 1024 * 1024
        val JSON = "application/json; charset=utf-8".toMediaType()
    }
}
