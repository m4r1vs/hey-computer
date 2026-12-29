package io.github.m4r1vs.heycomputer.widget

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardTrackReaderTest {
    private fun cover(track: String): CardNode =
        checkNotNull(Card.of(Json.parseToJsonElement("""{"title":"A","state":"active","children":[{"type":"cover","title":"B","track":$track}]}""")))
            .children.single()

    private fun track(raw: String): Track? = (cover(raw) as CardNode.Cover).cover.track

    @Test
    fun aTrackIsRead() {
        val expected = Track(
            into = "main",
            state = StopState.NOW,
            isDraft = true,
            stops = listOf(Stop("Pipeline", "passed", StopState.DONE), Stop("Reviews", null, StopState.BAD)),
        )
        val raw = """{"into":"main","state":"now","draft":true,"stops":[
            {"label":"Pipeline","value":"passed","state":"done"},{"label":"Reviews","state":"bad"}]}"""
        assertEquals(expected, track(raw))
        assertNull(track("null"))
    }

    @Test
    fun anUnknownStateCostsNothing() {
        val track = checkNotNull(track("""{"state":"warn","stops":[{"label":"Pipeline","state":"skipped"},{"label":"Reviews"}]}"""))
        assertEquals(StopState.OPEN, track.state)
        assertFalse(track.isDraft)
        assertEquals(listOf(StopState.PLAIN, StopState.PLAIN), track.stops.map { it.state })
    }

    @Test
    fun everyExampleIsRead() {
        val files = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets/expand").listFiles { file -> file.name.startsWith("merge_request_") }!!
        assertTrue(files.isNotEmpty())
        for (file in files) {
            val card = checkNotNull(Card.of(Json.parseToJsonElement(file.readText()).jsonObject["view"])) { file.name }
            card.walk { assertFalse("${file.name}: $it", it is CardNode.Unknown) }
            assertTrue(file.name, (card.children.first() as CardNode.Cover).cover.track != null)
            card.walk { if (it is CardNode.Item) assertTrue("${file.name}: ${it.title}", it.icon != null) }
        }
    }
}
