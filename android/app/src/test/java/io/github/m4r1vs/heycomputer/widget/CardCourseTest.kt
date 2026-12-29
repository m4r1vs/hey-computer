package io.github.m4r1vs.heycomputer.widget

import androidx.compose.ui.unit.IntSize
import io.github.m4r1vs.heycomputer.ui.card.CardScenes
import io.github.m4r1vs.heycomputer.ui.card.ScenePart
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardCourseTest {
    private fun course(vararg points: CoursePoint, current: Int? = 0) =
        CardNode.Course("Regen in mm", "Böen in km/h", current, points.toList())

    private fun day(label: String) = CoursePoint(label, cover = CardCover(title = "On $label"))

    private val days = course(CoursePoint("Heute"), day("Di"), CoursePoint("Mi"))
    private val hours = course(day("15"), day("16"), current = null)
    private val cover = CardNode.Cover(CardCover(title = "Now"))
    private val fold = CardNode.Disclosure("Stunden", false, listOf(hours))
    private val card = Card("Wetter", isActive = true, children = listOf(cover, days, fold))
    private val courses = coursesOf(card)

    private fun title(chosen: ChosenPoint?) = coverOf(planOf(card), courses, chosen)?.title

    @Test
    fun aPressedPointTakesTheCoverUntilItIsLeft() {
        assertEquals(listOf(days, hours), courses)
        val chosen = days.pressed(0, 1, null)
        assertEquals("On Di", title(chosen))
        assertEquals(1, days.marked(0, chosen))
        assertNull("pressed again", days.pressed(0, 1, chosen))
        assertNull("back to now", days.pressed(0, 0, chosen))
        assertEquals("Now", title(null))
        assertEquals(0, days.marked(0, null))
    }

    @Test
    fun allCoursesOfACardShareOneChoice() {
        val chosen = hours.pressed(1, 1, days.pressed(0, 1, null))
        assertEquals("On 16", title(chosen))
        assertNull(days.marked(0, chosen))
        assertEquals(1, hours.marked(1, chosen))
        assertNull(hours.marked(1, null))
    }

    @Test
    fun aPointWithoutACoverCannotBePressed() {
        assertEquals(listOf(true, true, false), days.points.indices.map(days::canPress))
        val chosen = ChosenPoint(0, 1)
        assertEquals(chosen, days.pressed(0, 2, chosen))
    }

    @Test
    fun aMissingValueIsAGap() {
        assertEquals(listOf(0..1, 3..3), runsOf(listOf(4, 0, null, 7, null)))
        assertEquals(emptyList<IntRange>(), runsOf(listOf(null, null)))
    }

    @Test
    fun aPointSaysAllItsValues() {
        val point = CoursePoint("Sa", Sky.SLEET, -3, 1, 200, "2,4", "80", Tone.BAD, CardCover(title = "Schneeregen"))
        val points = course(point, CoursePoint("So"))
        assertEquals("Sa, Schneeregen, 1°, −3°, Regen in mm 2,4, Böen in km/h 80, Warning", points.words(0, "Warning"))
        assertEquals("So", points.words(1, "Warning"))
    }

    @Test
    fun columnsThatWouldBeTooNarrowScrollAndTheLastInViewIsCut() {
        fun columns(count: Int, room: CardRoom) = CourseColumns(course(*Array(count) { CoursePoint("$it") }), room)
        val phone = CardRoom(328f, 1f)
        val week = columns(7, phone)
        assertFalse(week.isScrolling)
        assertEquals(328f, week.width, 0.01f)
        val day = columns(12, phone)
        assertTrue(day.isScrolling && day.each >= 40f)
        assertEquals(0.5f, phone.width / day.each % 1, 0.01f)
        assertTrue("large text", columns(7, phone.copy(fontScale = 2f)).isScrolling)
        assertFalse(columns(12, CardRoom(700f, 1f)).isScrolling)
    }

    @Test
    fun aLongLabelIsCutAndDoesNotWidenEveryColumn() {
        val course = course(CoursePoint("x".repeat(120)), CoursePoint("Di"), CoursePoint("Mi"), CoursePoint("Do"))
        assertTrue(CourseColumns(course, CardRoom(328f, 1f)).each < 140f)
        assertTrue(CourseColumns(course, CardRoom(328f, 2f)).each > 180f)
        assertFalse("there is room", CourseColumns(course, CardRoom(700f, 1f)).isScrolling)
    }

    private fun days(vararg range: Pair<Int, Int>) =
        CourseHeights(course(*Array(range.size) { CoursePoint("$it", low = range[it].first, high = range[it].second) }))

    @Test
    fun aBarFillsWhatItsDayHasOfTheGroove() {
        val heights = days(-5 to 10, 3 to 3)
        assertEquals(0f to heights.height, heights.bar(-5, 10))
        val (top, bottom) = heights.bar(3, 3)
        assertEquals("a dot", CourseHeights.GROOVE_WIDTH, bottom - top, 0.01f)
        assertTrue(top > 0f && bottom < heights.height)
        assertEquals("all grooves are alike", heights.height, days(1 to 2).height, 0f)
    }

    @Test
    fun littleChangeLooksLikeLittle() {
        val heights = days(7 to 8)
        val (top, bottom) = heights.bar(7, 8)
        assertTrue(bottom - top < heights.height / 2)
        assertEquals("in the middle", heights.height / 2, (top + bottom) / 2, 0.01f)
    }

    @Test
    fun aLineGoesFromTheWarmestToTheColdestHour() {
        val heights = CourseHeights(course(CoursePoint("a", high = 10), CoursePoint("b", high = 2), CoursePoint("c")))
        assertEquals(0f, heights.y(10), 0f)
        assertEquals(heights.height, heights.y(2), 0.01f)
        val one = CourseHeights(course(CoursePoint("a", high = 4)))
        assertEquals("one value only", one.height / 2, one.y(4), 0.01f)
    }

    @Test
    fun hoursThatAreAboutAsWarmHaveNoLine() {
        fun heights(vararg highs: Int?) = CourseHeights(course(*Array(highs.size) { CoursePoint("$it", high = highs[it]) }))
        assertFalse(heights(7, 7, null, 7).hasLine)
        assertFalse(heights(7, 8).hasLine)
        assertEquals("and no room for one", 0f, heights(7, 8).height, 0f)
        assertFalse("nor has one hour", heights(4).hasLine)
        assertTrue(heights(7, 9).hasLine && heights(7, 9).height > 0f)
        assertFalse("days have grooves", days(5 to 9).hasLine)
        assertTrue(days(5 to 5).height > 0f)
    }

    @Test
    fun aLittleRainHasOnlyItsNumbers() {
        fun hasBand(vararg amounts: Int?, low: Int? = null) =
            course(*Array(amounts.size) { CoursePoint("$it", low = low, high = 9, amount = amounts[it]) }).hasBand
        assertFalse("0.9 mm in an hour", hasBand(75, null, 225, 0))
        assertTrue("1 mm", hasBand(75, 250))
        assertFalse("0.9 mm in a day", hasBand(90, 0, low = 2))
        assertTrue("1 mm", hasBand(100, 0, low = 2))
        assertTrue("dry", hasBand(0, 0))
    }

    /** The limits are those of a scale that is made in Rust. */
    @Test
    fun theCardsOfTheDaemonAreCalmOrNot() {
        fun first(name: String): CardNode.Course {
            val file = File(checkNotNull(System.getProperty("hc.fixtures.path")), "widgets/expand/$name.json")
            val view = Json.parseToJsonElement(file.readText()).jsonObject["view"]
            return coursesOf(checkNotNull(Card.of(view))).first()
        }
        val calm = first("weather_calm_evening")
        assertFalse(calm.hasBand || CourseHeights(calm).hasLine)
        val storm = first("weather_storm_day")
        assertTrue(storm.hasBand && CourseHeights(storm).hasLine)
        assertTrue(first("weather_rain_week").hasBand)
    }

    @Test
    fun aChosenPointIsFoundInTheNextVersionOfItsCard() {
        val chosen = ChosenPoint(0, 1)
        val pick = chosen.picked(courses)!!
        assertEquals(chosen, pick.pointIn(courses))
        val course = courses.first()
        assertEquals("an hour later", ChosenPoint(0, 0), pick.pointIn(listOf(course.copy(points = course.points.drop(1)))))
        assertNull("it is over", pick.pointIn(listOf(course.copy(points = course.points.drop(2)))))
        assertNull("nothing to show", pick.pointIn(listOf(course.copy(points = course.points.map { it.copy(cover = null) }))))
        assertNull(pick.pointIn(emptyList()))
    }

    @Test
    fun aPictureIsNotDecodedAgainForTheRoomItWasMadeFor() {
        val own = IntSize(1456, 760)
        for (room in listOf(IntSize(861, 692), IntSize(1236, 830), IntSize(2320, 830), IntSize(700, 1500))) {
            val part = ScenePart.of(own, room)
            assertTrue("$room", part.fits(part.crop.size))
            assertTrue("$room", part.whole.width <= own.width && part.crop.height <= own.height)
        }
        val small = ScenePart.of(own, IntSize(861, 400)).crop.size
        assertFalse("too few pixels", ScenePart.of(own, IntSize(861, 692)).fits(small))
        val large = ScenePart.of(own, IntSize(1236, 700)).crop.size
        assertFalse("far too many", ScenePart.of(own, IntSize(600, 400)).fits(large))
    }

    /** They are links into `assets/scenes`: a new name without one would be a dark tile. */
    @Test
    fun everySceneHasItsPicture() {
        for (scene in Scene.entries) assertTrue("$scene", File("src/main/assets", CardScenes.fileOf(scene)).length() > 1000)
    }
}
