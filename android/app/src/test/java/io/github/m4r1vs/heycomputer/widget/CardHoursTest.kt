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

class CardHoursTest {
    /** About as wide as the letters of the app. */
    private fun widthOf(text: String, scale: Float = 1f) = text.length * 6.6f * scale

    private fun places(hours: Hours, right: Float = 312f, scale: Float = 1f) =
        HoursPlaces(hours, 16f, right, 60f * scale, scale) { text, _ -> widthOf(text, scale) }

    private fun day(vararg spans: Span, now: Int? = null) =
        Hours(from = 600, to = 900, now = now, rows = listOf(HoursRow(spans = spans.toList())))

    private val fixtures = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets/expand")
        .listFiles { file -> file.name.startsWith("calendar_") }!!
        .associate { it.nameWithoutExtension to checkNotNull(Card.of(Json.parseToJsonElement(it.readText()).jsonObject["view"])) }
        // The list of other appointments has none.
        .filterValues { it.children.first() is CardNode.Cover }

    private fun hoursOf(card: Card) = (card.children.first() as CardNode.Cover).cover.hours!!

    @Test
    fun whatGoesOnOutsideIsCutOffAtTheEdge() {
        val places = places(day(), right = 316f)
        assertEquals(16f, places.x(600), 0.01f)
        assertEquals(316f, places.x(900), 0.01f)
        val whole = places.span(Span(-500, 5000), 0)!!
        assertEquals(16f, whole.left, 0.01f)
        assertEquals(316f - 1.5f, whole.right, 0.01f)
        assertEquals(76f, places.span(Span(500, 660), 0)!!.right + 1.5f, 0.01f)
        assertNull("over before it", places.span(Span(500, 600), 0))
        assertNull("begins after it", places.span(Span(900, 960), 0))
        assertTrue("takes no time, and is seen", places.span(Span(700, 700), 0)!!.width >= 3f)
    }

    @Test
    fun thoseAtOneTimeStandBelowEachOther() {
        val places = places(day())
        val spans = List(8) { places.span(Span(600, 700, lane = it, lanes = 8), 0)!! }
        for ((above, below) in spans.zipWithNext()) assertTrue(above.bottom < below.top)
        assertTrue(spans.all { it.height > 1f })
        assertEquals(places.row(0).bottom, spans.last().bottom, 0.01f)
    }

    @Test
    fun aDayWithNothingPlannedHasNoAxisAndAWeekKeepsItsRows() {
        assertFalse(day().isDrawn)
        assertFalse(day(Span(600, 900, look = Look.FREE)).isDrawn)
        assertTrue(day(Span(600, 700)).isDrawn)
        assertFalse(Hours(0, 1).isDrawn)
        assertTrue(hoursOf(fixtures.getValue("calendar_week_empty")).isDrawn)
    }

    @Test
    fun aTimeOutsideOfTheHoursIsNotShown() {
        for (now in listOf(null, -500, 599, 901, 5000)) {
            val places = places(day(now = now).copy(ticks = listOf(Tick(600, "10"), Tick(660, "11"))))
            assertNull("$now", places.rowOfNow)
            assertEquals("$now hides no hour", 2, places.ticks({ 12f }, null).size)
        }
        assertEquals(0, places(day(now = 900)).rowOfNow)
    }

    @Test
    fun aWeekWithNothingInItsHoursCanStillBeChosenFrom() {
        val week = Hours(600, 900, rows = List(7) { HoursRow("Mo", "$it") })
        assertTrue(week.isDrawn)
        assertEquals(6, places(week).run { row(6) }.let { (it.top / it.height).toInt() })
    }

    @Test
    fun whatIsOutsideOfTheHoursIsNotDrawnAtTheirEdge() {
        val places = places(day())
        for ((from, to) in listOf(0 to 599, 0 to 600, 300 to 300, 900 to 960, 1000 to 1100)) {
            assertNull("$from to $to", places.span(Span(from, to, look = Look.SOLID), 0))
        }
        assertNotNull("without a length", places.span(Span(600, 600, look = Look.SOLID), 0))
    }

    @Test
    fun aDayIsAsHighAsAFinger() = assertTrue(places(Hours(600, 900, rows = List(7) { HoursRow("Mo", "$it") })).rowHeight >= 48f)

    @Test
    fun aTitleIsWhereThereIsRoomOrNowhere() {
        fun titles(vararg spans: Span) = places(day(*spans), right = 316f).titles(0)
        val after = titles(Span(600, 660, title = "Lunch")).single()
        assertTrue(after.left > 76f)
        val before = titles(Span(840, 900, title = "Lunch")).single()
        assertTrue(before.left + widthOf("Lunch") < 256f)
        assertEquals(emptyList<HoursTitle>(), titles(Span(600, 900, title = "Lunch")))
        assertEquals("not on the next one", emptyList<HoursTitle>(), titles(Span(600, 660, title = "Lunch"), Span(670, 880)))
    }

    /** On every example, in every width: no word on another, on an entry or cut off. */
    @Test
    fun noWordsStandOnEachOther() {
        var titles = 0
        for ((name, card) in fixtures) {
            val hours = hoursOf(card)
            for (scale in listOf(1f, 1.3f, 2f)) for (right in 260..760 step 25) {
                val places = places(hours, right.toFloat(), scale)
                for ((index, row) in hours.rows.withIndex()) {
                    val words = places.titles(index)
                    titles += words.size
                    val at = "$name, row $index, $right, $scale"
                    for (word in words) {
                        assertTrue(at, word.left >= places.start && word.left + widthOf(word.text, scale) <= places.right + 0.01f)
                        for (span in row.spans.filter { it.look != Look.FREE }) {
                            val entry = places.span(span, index) ?: continue
                            val isBeside = word.left + widthOf(word.text, scale) <= entry.left || entry.right <= word.left
                            assertTrue("$at: ${word.text} on ${span.title}", isBeside || word.middle !in entry.top..entry.bottom)
                        }
                    }
                    for (one in words) for (other in words) if (one !== other && one.middle == other.middle) {
                        assertTrue(at, one.left + widthOf(one.text, scale) <= other.left || other.left + widthOf(other.text, scale) <= one.left)
                    }
                }
                val names = hours.rows.indices.flatMap { places.titles(it) }.filter { it.kind == HoursText.PANE }
                assertEquals("$name: said once", names.distinctBy { it.text }, names)
                val ticks = places.ticks({ widthOf(it, scale) }, hours.nowText?.let { widthOf(it, scale) })
                    .map { places.tick(it.at, widthOf(it.text, scale)) to widthOf(it.text, scale) }
                for ((one, next) in ticks.zipWithNext()) assertTrue("$name: hours", one.first + one.second <= next.first)
            }
        }
        assertTrue(titles > 100)
    }

    @Test
    fun aPressedRowShowsItsPageUntilItIsPressedAgain() {
        val pages = pagesOf(fixtures.getValue("calendar_week"))!!
        assertEquals("belongs to no row", 7, pages.shown(null))
        val chosen = pages.pressed(3, null)
        assertEquals(3, pages.shown(chosen))
        assertEquals(1, pages.shown(pages.pressed(1, chosen)))
        assertEquals(7, pages.shown(pages.pressed(3, chosen)))
        val ofToday = pages.copy(current = 1)
        assertNull("the one it is about at first", ofToday.pressed(1, 3))
        assertNull(ofToday.pressed(1, null))
        assertNull(pagesOf(fixtures.getValue("calendar_week_empty")))
    }

    @Test
    fun aChosenDayIsFoundInTheNextVersionOfItsCard() {
        val days = hoursOf(fixtures.getValue("calendar_week")).dayNames
        val pick = Pick(0, 3, days[3])
        assertEquals(3, pick.placeIn(days))
        assertEquals(2, pick.placeIn(days.drop(1)))
        assertNull("another week", pick.placeIn(days.map { "$it." }))
    }

    @Test
    fun aRowSaysItsWholeDay() {
        val card = fixtures.getValue("calendar_week")
        val hours = hoursOf(card)
        val words = hours.rows.indices.map { hours.words(it, pagesOf(card)) }
        assertEquals("all of it, and not only what has room for its name", "Dienstag, 12. Januar, Stand-up, Vorstellung im Lenkungskreis", words[1])
        assertTrue(words[5], "Geburtstag Oma" in words[5])
        assertEquals("nothing is planned", "Sonntag, 17. Januar", words[6])
        assertEquals("without its page", "So 17", hours.words(6, null))
        val trip = hoursOf(fixtures.getValue("calendar_week_trip"))
        assertTrue("Skitouren im Lesachtal" in trip.words(4, null))
        assertFalse("Skitouren im Lesachtal" in trip.words(1, null))
    }

    /** What a cover says stands large above everything, so nothing below it says it as a heading again. */
    @Test
    fun noTitleIsDoubled() {
        for ((name, card) in fixtures) {
            val plan = planOf(card)
            assertNotNull("$name: in the place of the title of the card", plan.cover)
            val parts = plan.blocks.flatMap { block ->
                when (block) {
                    is CardBlock.Part -> listOf(block)
                    is CardBlock.Pages -> block.pages.flatten().filterIsInstance<CardBlock.Part>()
                    else -> emptyList()
                }
            }
            assertTrue(name, parts.none { it.title == plan.cover!!.title })
            if (name.startsWith("calendar_event")) {
                val titles = hoursOf(card).rows.flatMap { it.spans }.mapNotNull { it.title }
                assertFalse(name, plan.cover!!.title in titles)
            }
        }
    }

    @Test
    fun aWeekHasAPageForEachRow() {
        val block = planOf(fixtures.getValue("calendar_week_full")).blocks.filterIsInstance<CardBlock.Pages>().single()
        assertEquals(8, block.pages.size)
        assertTrue(block.pages.all { it.single() is CardBlock.Part })
    }

    @Test
    fun aButtonInAnAgendaIsAPlaceOnEachPage() {
        val button = CardNode.Button("join", "Join", Tone.NEUTRAL, null, CardAction.Host("a"))
        val agenda = CardNode.Agenda(listOf(Entry("A", button = button)))
        val card = Card("Week", isActive = true, children = listOf(CardNode.Pages(0, listOf(emptyList(), listOf(agenda)))))
        assertSameButton(button, card)
        val blocks = planOf(card).blocks
        assertTrue(blocks.hasPlaceFor("join"))
        assertTrue((blocks.single() as CardBlock.Pages).pages[1].single().isPlaceFor("join"))
        assertFalse(blocks.hasPlaceFor("leave"))
    }

    private fun assertSameButton(button: CardNode.Button, card: Card) {
        val found = mutableListOf<CardNode>()
        card.walk { if (it is CardNode.Button) found += it }
        assertEquals(listOf<CardNode>(button), found)
    }

    @Test
    fun timesStandBesideTheirEntriesWhereThatLeavesRoom() {
        assertEquals(45f, CardRoom(296f, 1f).agendaTimes(45f)!!, 0f)
        assertEquals("a long one wraps", 80f, CardRoom(296f, 1f).agendaTimes(200f)!!, 0f)
        assertNull(CardRoom(296f, 2f).agendaTimes(90f))
        assertNotNull(CardRoom(700f, 2f).agendaTimes(90f))
    }
}
