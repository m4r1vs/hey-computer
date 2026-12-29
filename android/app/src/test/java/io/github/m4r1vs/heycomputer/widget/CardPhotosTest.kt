package io.github.m4r1vs.heycomputer.widget

import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageBitmapConfig
import androidx.compose.ui.graphics.colorspace.ColorSpace
import androidx.compose.ui.graphics.colorspace.ColorSpaces
import androidx.compose.ui.unit.IntSize
import io.github.m4r1vs.heycomputer.widget.CardPhotos.Decoded
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import java.util.Base64
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardPhotosTest {
    private class Photo(val says: String, size: IntSize) : ImageBitmap {
        override val width = size.width
        override val height = size.height
        override val colorSpace: ColorSpace = ColorSpaces.Srgb
        override val hasAlpha = false
        override val config = ImageBitmapConfig.Argb8888
        override fun readPixels(
            buffer: IntArray, startX: Int, startY: Int, width: Int, height: Int, bufferOffset: Int, stride: Int,
        ) = Unit
        override fun prepareToDraw() = Unit
    }

    private val soup = CardKey(7L, "recipe")
    private val phone = IntSize(1000, 660)
    private val asked = mutableListOf<Request.WidgetPicture>()
    private var answer: suspend () -> Reply.WidgetPicture? = { sent("soup", "e1") }

    private val photos = CardPhotos(
        main = Dispatchers.Unconfined,
        decoding = Dispatchers.Unconfined,
        maxBytes = 3L * 4 * 1000 * 660,
        decode = { bytes, room ->
            String(bytes).let {
                check(it != "broken")
                if (it == "stamp") Decoded(Photo(it, IntSize(300, 200)), true) else Decoded(Photo(it, room), false)
            }
        },
        ask = { asked += it; answer() },
    )

    private fun sent(says: String, etag: String?) = Reply.WidgetPicture(
        "sent", etag, "image/jpeg", Base64.getEncoder().encodeToString(says.toByteArray()),
    )

    private fun ImageBitmap?.says() = (this as Photo?)?.says

    @Test
    fun oneIsAskedForOnceWhileTheConversationIsOpen() = runTest {
        val opening = photos.open()
        assertNull(opening.seen(soup))
        repeat(2) { assertEquals("soup", opening.load(soup, "r1", phone).says()) }
        assertEquals(listOf(Request.WidgetPicture(7L, "recipe", "r1", null)), asked)
        assertEquals("the overlay shows it at once", "soup", photos.open().seen(soup).says())
    }

    @Test
    fun openedAgainItIsOnlySentIfItIsAnotherOne() = runTest {
        photos.open().load(soup, "r1", phone)
        answer = { Reply.WidgetPicture("unchanged", "e1") }
        assertEquals("soup", photos.open().load(soup, "r1", phone).says())
        answer = { sent("better soup", "e2") }
        assertEquals("better soup", photos.open().load(soup, "r1", phone).says())
        assertEquals(listOf(null, "e1", "e1"), asked.map { it.etag })
    }

    @Test
    fun oneThatIsMissingIsAskedForAgainOnlyWhenOpenedAgain() = runTest {
        for (nothing in listOf(null, Reply.WidgetPicture("missing"), Reply.WidgetPicture("moved"), sent("broken", "e"), Reply.WidgetPicture("sent"))) {
            asked.clear()
            photos.clear()
            answer = { nothing }
            val opening = photos.open()
            assertFalse("its room is kept until then", opening.isMissing(soup, "r1"))
            repeat(2) { assertNull(opening.load(soup, "r1", phone)) }
            assertTrue(opening.isMissing(soup, "r1"))
            assertFalse("a new version may have one", opening.isMissing(soup, "r2"))
            assertEquals("$nothing", 1, asked.size)
            assertEquals("without an answer nothing is known: $nothing", nothing != null, photos.open().isMissing(soup, "r1"))
        }
        answer = { sent("soup", "e1") }
        assertEquals("soup", photos.open().load(soup, "r1", phone).says())
        assertFalse(photos.open().isMissing(soup, "r1"))
    }

    @Test
    fun whatTheOtherPlaceHasLoadedIsFound() = runTest {
        answer = { null }
        val app = photos.open()
        assertNull(app.load(soup, "r1", phone))
        answer = { sent("soup", "e1") }
        photos.open().load(soup, "r1", phone)
        assertFalse(app.isMissing(soup, "r1"))
        repeat(2) { assertEquals("soup", app.load(soup, "r1", phone).says()) }
        assertEquals(2, asked.size)
    }

    @Test
    fun aFailedWebPhotoIsTriedAgainWhenOpenedAgain() {
        val opening = photos.open()
        assertFalse(opening.hasFailed("https://example.org/soup.jpg"))
        opening.fail("https://example.org/soup.jpg")
        assertTrue(opening.hasFailed("https://example.org/soup.jpg"))
        assertFalse(photos.open().hasFailed("https://example.org/soup.jpg"))
    }

    @Test
    fun withoutAConnectionTheOneThatIsHereStays() = runTest {
        photos.open().load(soup, "r1", phone)
        answer = { null }
        assertEquals("soup", photos.open().load(soup, "r1", phone).says())
        assertNull("another version can have another photo", photos.open().load(soup, "r2", phone))
    }

    @Test
    fun oneWhoseFileIsGoneGoes() = runTest {
        photos.open().load(soup, "r1", phone)
        answer = { Reply.WidgetPicture("missing") }
        val opening = photos.open()
        assertNull(opening.load(soup, "r1", phone))
        assertNull(opening.seen(soup))
    }

    @Test
    fun aNewVersionOfTheCardIsAskedForAnew() = runTest {
        val opening = photos.open()
        opening.load(soup, "r1", phone)
        answer = { Reply.WidgetPicture("unchanged", "e1") }
        assertEquals("until then the old one is seen", "soup", opening.seen(soup).says())
        repeat(2) { assertEquals("soup", opening.load(soup, "r2", phone).says()) }
        assertEquals(listOf("r1" to null, "r2" to "e1"), asked.map { it.rev to it.etag })
    }

    @Test
    fun forMuchMoreRoomItIsSentAgain() = runTest {
        val opening = photos.open()
        opening.load(soup, "r1", phone)
        opening.load(soup, "r1", IntSize(1100, 700))
        assertEquals("that much larger does not show", 1, asked.size)
        opening.load(soup, "r1", IntSize(2000, 900))
        assertEquals("the bytes are not here any more", listOf(null, null), asked.map { it.etag })
    }

    @Test
    fun allOfASmallOneIsEnough() = runTest {
        answer = { sent("stamp", "e1") }
        val opening = photos.open()
        opening.load(soup, "r1", phone)
        opening.load(soup, "r1", IntSize(4000, 2000))
        assertEquals(1, asked.size)
    }

    @Test
    fun scrolledAwayItGoesOn() = runTest {
        val slow = CompletableDeferred<Unit>()
        answer = { slow.await(); sent("soup", "e1") }
        val opening = photos.open()
        launch { opening.load(soup, "r1", IntSize(100, 100)) }.also { testScheduler.runCurrent() }.cancelAndJoin()
        val again = async { opening.load(soup, "r1", phone) }
        testScheduler.runCurrent()
        slow.complete(Unit)
        assertEquals("for the room it has now", 1000, again.await()!!.width)
        assertEquals(1, asked.size)
    }

    @Test
    fun whoLeavesTheConversationEndsIt() = runTest {
        var isEnded = false
        answer = { try { awaitCancellation() } finally { isEnded = true } }
        val opening = photos.open()
        val waiting = launch { opening.load(soup, "r1", phone) }
        testScheduler.runCurrent()
        opening.close()
        waiting.join()
        assertTrue(isEnded && opening.isClosed)
    }

    @Test
    fun twoAreLoadedAtOnce() = runTest {
        val slow = CompletableDeferred<Unit>()
        answer = { slow.await(); sent("soup", "e1") }
        val opening = photos.open()
        val all = List(5) { async { opening.load(CardKey(it.toLong(), "recipe"), "r1", phone) } }
        testScheduler.runCurrent()
        assertEquals(2, asked.size)
        slow.complete(Unit)
        assertTrue(all.awaitAll().all { it.says() == "soup" })
    }

    @Test
    fun thoseSeenLastAreKept() = runTest {
        val opening = photos.open()
        for (turn in 0L..4L) {
            opening.load(CardKey(turn, "recipe"), "r1", phone)
            opening.seen(CardKey(0L, "recipe"))
        }
        assertEquals(listOf(0L, 3L, 4L), (0L..4L).filter { opening.seen(CardKey(it, "recipe")) != null })
        photos.trim()
        assertNull(opening.seen(CardKey(4L, "recipe")))
        assertEquals("it comes again", "soup", opening.load(CardKey(4L, "recipe"), "r1", phone).says())
    }

    @Test
    fun nothingOfAnotherServerStays() = runTest {
        photos.open().load(soup, "r1", phone)
        val slow = CompletableDeferred<Unit>()
        answer = { slow.await(); sent("late soup", "e9") }
        val late = async { photos.open().load(CardKey(8L, "recipe"), "r1", phone) }
        testScheduler.runCurrent()
        photos.clear()
        slow.complete(Unit)
        late.await()
        assertNull(photos.open().seen(soup))
        assertNull(photos.open().seen(CardKey(8L, "recipe")))
    }

    @Test
    fun aPhotoIsNoLargerThanWhereItIsSeen() {
        assertEquals(IntSize(1000, 750), sizeToCover(IntSize(4000, 3000), phone))
        assertEquals(IntSize(1000, 1333), sizeToCover(IntSize(3000, 4000), phone))
        assertEquals("a small one is not enlarged", IntSize(300, 200), sizeToCover(IntSize(300, 200), phone))
        val panorama = sizeToCover(IntSize(12000, 900), phone)
        assertEquals("one texture", 4096, panorama.width)
        assertEquals(IntSize(1, 1), sizeToCover(IntSize(1, 1), phone))
        assertFalse(isBest(IntSize(1000, 750), IntSize(4000, 3000), phone))
        assertTrue(isBest(IntSize(300, 200), IntSize(300, 200), phone))
        assertTrue("no larger one can be drawn", isBest(panorama, IntSize(12000, 900), phone))
    }
}
