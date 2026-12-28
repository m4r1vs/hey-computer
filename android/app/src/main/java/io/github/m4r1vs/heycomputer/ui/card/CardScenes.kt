package io.github.m4r1vs.heycomputer.ui.card

import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.Rect
import android.util.LruCache
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import io.github.m4r1vs.heycomputer.widget.Scene
import java.io.IOException
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The pictures that come with the app: `assets/scenes`, the same files on every host. The words on them are white,
 * and each was made for that: calm and dark at the left, with what there is to see at the right.
 */
internal object CardScenes {
    /** Three or four of a phone. The files are small and quick to read. */
    private const val CACHE_BYTES = 12 * 1024 * 1024

    /** With the size of its file, which says how much of it a room can show. */
    private class Loaded(val bitmap: Bitmap, val own: IntSize) {
        val size get() = IntSize(bitmap.width, bitmap.height)
    }

    private val loading = Dispatchers.IO.limitedParallelism(1)

    private val cache = object : LruCache<Scene, Loaded>(CACHE_BYTES) {
        override fun sizeOf(key: Scene, value: Loaded) = value.bitmap.allocationByteCount
    }

    /** It can have another size than it was asked for last. */
    fun cached(scene: Scene): Bitmap? = cache[scene]?.bitmap

    /** The part of the picture that [room] shows, in as many pixels. */
    suspend fun load(assets: AssetManager, scene: Scene, room: IntSize): Bitmap? {
        cache[scene]?.takeIf { ScenePart.of(it.own, room).fits(it.size) }?.let { return it.bitmap }
        return withContext(loading) {
            try {
                var own = IntSize.Zero
                ImageDecoder.decodeBitmap(ImageDecoder.createSource(assets, fileOf(scene))) { decoder, info, _ ->
                    own = IntSize(info.size.width, info.size.height)
                    val part = ScenePart.of(own, room)
                    decoder.setTargetSize(part.whole.width, part.whole.height)
                    decoder.crop = with(part.crop) { Rect(left, top, right, bottom) }
                }.also { cache.put(scene, Loaded(it, own)) }
            } catch (_: IOException) {
                null
            }
        }
    }

    /** Where there is something to see, from the left. It stays in view on a narrow card. */
    const val FOCUS = 0.72f

    fun fileOf(scene: Scene): String = "scenes/${scene.name.lowercase()}.webp"
}

/** The [crop] of a picture that is decoded as large as [whole]. */
internal data class ScenePart(val whole: IntSize, val crop: IntRect) {
    /** Whether a picture of the size [made] can stand for it: it has as many pixels, and not many more. */
    fun fits(made: IntSize): Boolean =
        crop.width in made.width * 9 / 10..made.width && crop.height in made.height * 9 / 10..made.height

    companion object {
        /** What [room] shows of a picture whose file is as large as [own]. */
        fun of(own: IntSize, room: IntSize): ScenePart {
            val scale = maxOf(room.width.toFloat() / own.width, room.height.toFloat() / own.height)
            // More pixels than the file has would only be memory.
            val kept = scale.coerceAtMost(1f)
            val whole = IntSize((own.width * kept).roundToInt(), (own.height * kept).roundToInt())
            val width = (room.width * kept / scale).roundToInt().coerceIn(1, whole.width)
            val height = (room.height * kept / scale).roundToInt().coerceIn(1, whole.height)
            val corner = IntOffset(((whole.width - width) * CardScenes.FOCUS).roundToInt(), (whole.height - height) / 2)
            return ScenePart(whole, IntRect(corner, IntSize(width, height)))
        }
    }
}
