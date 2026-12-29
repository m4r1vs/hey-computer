package io.github.m4r1vs.heycomputer.widget

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardTrackTest {
    private val phone = CardRoom(380f, 1f)

    private fun track(name: String): Track {
        val file = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets/expand/merge_request_$name.json")
        val card = checkNotNull(Card.of(Json.parseToJsonElement(file.readText()).jsonObject["view"]))
        return checkNotNull(checkNotNull(planOf(card).cover).track)
    }

    @Test
    fun theLineGoesAcrossWhereAllWordsHaveRoom() {
        assertNotNull(phone.trackAcross(listOf(60f, 60f, 60f, 60f)))
        assertNull(phone.trackAcross(listOf(90f, 90f, 90f, 90f)))
        assertNotNull(CardRoom(720f, 1f).trackAcross(listOf(90f, 90f, 90f, 90f)))
        assertNotNull("a wide one between narrow ones", phone.trackAcross(listOf(50f, 85f, 50f, 50f)))
    }

    @Test
    fun wordsDoNotReachTheEdge() {
        assertNotNull(phone.trackAcross(listOf(60f, 60f)))
        assertNull("they are far apart, but the first is cut", phone.trackAcross(listOf(120f, 60f)))
        assertNull("and here the last", phone.trackAcross(listOf(60f, 140f)))
        assertNull(phone.trackAcross(listOf(400f)))
    }

    @Test
    fun theStopsAreBetweenTheEnds() {
        for (width in listOf(280f, 328f, 380f, 560f, 720f)) {
            for (count in 0..4) {
                val places = checkNotNull(CardRoom(width, 1f).trackAcross(List(count) { 10f })) { "$width $count" }
                assertEquals(count, places.stops.size)
                assertEquals(places.stops.sorted(), places.stops)
                for (stop in places.stops) assertTrue(stop in places.leaves + places.bend..places.joins - places.bend)
            }
        }
    }

    @Test
    fun theLineIsDrawnToWhatHoldsItUp() {
        assertEquals(2, track("review").held)
        assertEquals(1, track("long").held)
        assertNull(track("ready").held)
        assertTrue(track("ready").isThrough)
        assertTrue(track("merged").isThrough)
        assertFalse(track("bad").isThrough)
        assertFalse("nothing holds it up, but it is open", track("minimal").isThrough)
    }

    @Test
    fun warningsHoldNothingUp() {
        val stops = listOf(StopState.DONE, StopState.WARN).map { Stop("A", null, it) }
        assertTrue(Track("main", StopState.DONE, false, stops).isThrough)
        assertEquals(2, Track("main", StopState.OPEN, false, stops + Stop("B", null, StopState.OPEN)).held)
    }

    @Test
    fun itIsReadAsOneSentence() {
        assertEquals("NOR-240 In Review, Pipeline bestanden, Freigaben 1 von 2, Threads 3 offen, main", track("review").spoken)
        assertEquals("", track("minimal").spoken)
    }
}
