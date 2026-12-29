package io.github.m4r1vs.heycomputer.widget

import android.graphics.ImageDecoder
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.unit.IntSize
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import java.nio.ByteBuffer
import java.util.Base64
import kotlin.coroutines.CoroutineContext
import kotlin.math.roundToInt
import kotlin.math.sqrt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

/**
 * The photos of cards that lie in the owner's vault. They are kept in memory only, and only on the main thread. Each
 * place that shows a conversation has an [Opening] of its own.
 */
class CardPhotos(
    private val main: CoroutineContext = Dispatchers.Main.immediate,
    private val decoding: CoroutineDispatcher = Dispatchers.Default,
    private val maxBytes: Long = MAX_BYTES,
    private val decode: (bytes: ByteArray, room: IntSize) -> Decoded = ::decodeToCover,
    /** Null if there was no answer. */
    private val ask: suspend (Request.WidgetPicture) -> Reply.WidgetPicture?,
) {
    /** If it [isBest], the same file gives no larger one. */
    class Decoded(val image: ImageBitmap, val isBest: Boolean)

    private class Kept(val rev: String, val etag: String?, val photo: Decoded) {
        val bytes = 4L * photo.image.width * photo.image.height

        // A little smaller than its room does not show, and an edge that is dragged would ask at each step.
        fun fills(room: IntSize) = photo.isBest ||
            photo.image.width * ENOUGH >= room.width && photo.image.height * ENOUGH >= room.height
    }

    /** What is known of one server. */
    private class Known {
        /** By when they were seen last. */
        val kept = LinkedHashMap<CardKey, Kept>(16, 0.75f, true)

        /** The versions that had no photo when the daemon was asked last. */
        val gone = mutableMapOf<CardKey, String>()
    }

    private var known = Known()

    /** One is in memory twice or more until it is decoded. */
    private val atOnce = Semaphore(2)

    /** They were of another server. What still comes from there goes to what was known of that. */
    fun clear() {
        known = Known()
    }

    /** Memory is short. Whatever is on the screen stays there. */
    fun trim() = known.kept.clear()

    private fun LinkedHashMap<CardKey, Kept>.keep(key: CardKey, photo: Kept) {
        put(key, photo)
        while (size > 1 && values.sumOf { it.bytes } > maxBytes) remove(keys.first())
    }

    fun open() = Opening()

    /**
     * From when a conversation is opened until it is left. In that time the daemon is asked once for each version of a
     * card, also if it had no photo or could not be reached: the next opening asks again, as the file can come later.
     */
    inner class Opening {
        private val scope = CoroutineScope(SupervisorJob() + main)
        private val had = mutableMapOf<CardKey, Pair<String, Boolean>>()
        private val loads = mutableMapOf<Pair<CardKey, String>, Deferred<ImageBitmap?>>()
        private val rooms = mutableMapOf<CardKey, IntSize>()
        private val failed = mutableSetOf<String>()

        val isClosed: Boolean get() = !scope.isActive

        /** What there is to show until [load] is through. */
        fun seen(key: CardKey): ImageBitmap? = known.kept[key]?.photo?.image

        /** It was asked for, here or before, and there was none. */
        fun isMissing(key: CardKey, rev: String): Boolean =
            known.kept[key]?.rev != rev && (had[key] == rev to false || known.gone[key] == rev)

        /** The photo of a website did not come. */
        fun hasFailed(url: String): Boolean = url in failed

        fun fail(url: String) {
            failed += url
        }

        /**
         * The photo of version [rev] of a card, or null for a card without one. It goes on if the card is scrolled away,
         * so that it does not start anew each time.
         */
        suspend fun load(key: CardKey, rev: String, room: IntSize): ImageBitmap? {
            rooms[key] = room
            val load = loads[key to rev] ?: scope.async(start = CoroutineStart.LAZY) {
                try {
                    find(key, rev)
                } finally {
                    loads.remove(key to rev)
                }
            }.also { loads[key to rev] = it }
            return load.await()
        }

        /** The conversation was left, or is not to be seen any more. */
        fun close() = scope.cancel()

        private suspend fun find(key: CardKey, rev: String): ImageBitmap? {
            val known = known
            val old = known.kept[key]
            // The other place that shows it can have loaded it.
            val isHere = old != null && old.rev == rev
            val isFilled = old != null && old.fills(rooms.getValue(key))
            val before = had[key]?.takeIf { it.first == rev }?.second
            if (before == false && !isHere) return null
            if (before != null && isHere && isFilled) return old.photo.image
            val etag = old?.etag?.takeIf { isFilled }
            val new = atOnce.withPermit {
                val reply = ask(Request.WidgetPicture(key.turnId, key.cardId, rev, etag))
                if (reply != null) known.gone[key] = rev
                when (reply?.outcome) {
                    "sent" -> keptOf(reply, rev, rooms.getValue(key))
                    "unchanged" -> old?.takeIf { etag != null }?.let { Kept(rev, it.etag, it.photo) }
                    // Without an answer, the one that is here is still the best that is known of this version.
                    null -> old?.takeIf { isHere }
                    else -> null
                }
            }
            if (new == null) {
                known.kept.remove(key)
            } else {
                known.kept.keep(key, new)
                known.gone.remove(key)
            }
            had[key] = rev to (new != null)
            return new?.photo?.image
        }
    }

    private suspend fun keptOf(reply: Reply.WidgetPicture, rev: String, room: IntSize): Kept? = withContext(decoding) {
        try {
            Kept(rev, reply.etag, decode(Base64.getDecoder().decode(reply.dataBase64 ?: return@withContext null), room))
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        } catch (_: OutOfMemoryError) {
            null
        }
    }

    companion object {
        /** Three or four that fill a phone. */
        private const val MAX_BYTES = 48L * 1024 * 1024

        /** How much larger a photo can be drawn than it is. */
        const val ENOUGH = 1.25f
    }
}

/** What [CardPhotos] needs to know of one card. */
data class StoredPhoto(val photos: CardPhotos.Opening, val key: CardKey, val rev: String)

private fun decodeToCover(bytes: ByteArray, room: IntSize): CardPhotos.Decoded {
    var isBest = false
    val image = ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
        val whole = IntSize(info.size.width, info.size.height)
        val size = sizeToCover(whole, room)
        isBest = isBest(size, whole, room)
        decoder.setTargetSize(size.width, size.height)
    }
    return CardPhotos.Decoded(image.asImageBitmap(), isBest)
}

/** It is all there is of [image], or as large as one may get. */
internal fun isBest(size: IntSize, image: IntSize, room: IntSize) =
    size == image || size.width < room.width || size.height < room.height

/** As small as [image] can get and still cover [room], but never so large that it cannot be drawn. */
internal fun sizeToCover(image: IntSize, room: IntSize): IntSize {
    val covering = maxOf(room.width.toDouble() / image.width, room.height.toDouble() / image.height)
    val most = minOf(sqrt(MAX_PIXELS / (image.width.toDouble() * image.height)), MAX_SIDE / maxOf(image.width, image.height))
    val scale = minOf(1.0, covering, most)
    return IntSize((image.width * scale).roundToInt().coerceAtLeast(1), (image.height * scale).roundToInt().coerceAtLeast(1))
}

private const val MAX_PIXELS = 4_000_000.0

/** What every GPU takes as one texture. */
private const val MAX_SIDE = 4096.0
