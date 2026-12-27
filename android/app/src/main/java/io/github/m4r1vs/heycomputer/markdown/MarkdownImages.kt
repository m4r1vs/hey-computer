package io.github.m4r1vs.heycomputer.markdown

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.util.LruCache
import androidx.annotation.VisibleForTesting
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit
import kotlin.math.ceil
import kotlin.math.sqrt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

/** [width] is the one of the file, in CSS pixels. The [bitmap] can be smaller. */
internal class LoadedImage(val bitmap: Bitmap, val width: Int)

/**
 * The web images of an answer. The answer chooses the address, so the client is one of its own: it
 * knows neither the device certificate nor cookies, and gives up on whatever is too large or slow.
 */
internal object MarkdownImages {
    private const val MAX_BYTES = 10L * 1024 * 1024
    private const val CACHE_BYTES = 32 * 1024 * 1024

    /** Each load holds a whole file in memory, and an answer can name many. */
    private val loading = Dispatchers.IO.limitedParallelism(3)

    private val client by lazy {
        OkHttpClient.Builder()
            .callTimeout(20, TimeUnit.SECONDS)
            .followSslRedirects(false)
            .build()
    }

    private val cache = object : LruCache<String, LoadedImage>(CACHE_BYTES) {
        override fun sizeOf(key: String, value: LoadedImage) = value.bitmap.allocationByteCount
    }

    fun cached(url: String): LoadedImage? = cache[url]

    /** For the gallery, whose addresses lead nowhere. */
    @VisibleForTesting
    fun put(url: String, image: LoadedImage) {
        cache.put(url, image)
    }

    /** Null if it is no https address or did not load. */
    suspend fun load(url: String): LoadedImage? {
        val address = imageAddress(url) ?: return null
        return try {
            withContext(loading) { fetch(address)?.let(::decode) }
                ?.also { cache.put(url, it) }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        } catch (_: OutOfMemoryError) {
            null
        }
    }

    /** A server that sends slowly would keep one of the few places, so leaving the answer ends the call. */
    private suspend fun fetch(address: HttpUrl): ByteArray? = suspendCancellableCoroutine { waiting ->
        val call = client.newCall(Request.Builder().url(address).build())
        waiting.invokeOnCancellation { call.cancel() }
        waiting.resumeWith(runCatching { call.execute().use(::bodyOf) })
    }

    private fun bodyOf(response: Response): ByteArray? {
        val source = response.body.source()
        // True once more than that has arrived, whatever the headers said.
        return if (!response.isSuccessful || source.request(MAX_BYTES + 1)) null else source.readByteArray()
    }

    private fun decode(bytes: ByteArray): LoadedImage {
        var width = 0
        val source = ImageDecoder.createSource(ByteBuffer.wrap(bytes))
        val bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            width = info.size.width
            decoder.setTargetSampleSize(imageSampleSize(width, info.size.height))
        }
        return LoadedImage(bitmap, width)
    }
}

private const val MAX_PIXELS = 4_000_000.0

/** What every GPU takes as one texture. */
private const val MAX_SIDE = 4096.0

/** Of how many pixels in a row one is kept, so that the image can be held and drawn. */
internal fun imageSampleSize(width: Int, height: Int): Int =
    ceil(maxOf(1.0, sqrt(width.toDouble() * height / MAX_PIXELS), maxOf(width, height) / MAX_SIDE)).toInt()

internal fun imageAddress(url: String): HttpUrl? = url.toHttpUrlOrNull()?.takeIf { it.isHttps }
