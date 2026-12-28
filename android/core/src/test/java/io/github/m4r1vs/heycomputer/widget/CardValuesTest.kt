package io.github.m4r1vs.heycomputer.widget

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardValuesTest {
    private val slider = CardNode.Slider("level", "Brightness", 0, 100, 10, 50, "%", null)
    private val choice =
        CardNode.Choice("dish", "Dish", "soup", null, listOf(CardNode.Option("soup", "Soup"), CardNode.Option("cake", "Cake")))
    private val card = Card(
        "Trip",
        isActive = true,
        children = listOf(
            CardNode.Item("Water the plants", name = "task.0", checked = true),
            CardNode.Section("More", listOf(CardNode.Toggle("quiet", "Quiet", false, null), slider)),
            choice,
            CardNode.Field("remark", "Remark", null, null),
            CardNode.Button("go", "Go", Tone.NEUTRAL, null, null),
        ),
    )

    @Test
    fun whatIsOutOfRangeIsBroughtIntoIt() {
        for ((given, shown) in listOf(-5L to 0L, 44L to 40L, 45L to 50L, 900L to 100L)) {
            val node = slider.copy(value = given)
            assertEquals(InputValue.Level(shown), node.initialValue())
            assertTrue(node.accepts(node.initialValue()!!))
        }
        assertEquals("no step reaches the end", 90L, slider.copy(max = 99).nearest(99))
        assertEquals(7L, slider.copy(min = 7, max = 3).nearest(5))
        assertNull(choice.copy(value = "salad").initialValue())
        assertEquals(InputValue.Text("a b"), CardNode.Field("f", "F", "a\nb", null).initialValue())
    }

    @Test
    fun changesAreLinesTheReaderCanRead() {
        val own = card.initialValues()
        assertEquals("Move it", card.composed("Move it", own, "Changes:"))
        val changed = own + mapOf(
            "task.0" to InputValue.Tick(false),
            "quiet" to InputValue.Tick(true),
            "level" to InputValue.Level(70),
            "dish" to InputValue.Text("cake"),
            "remark" to InputValue.Text("Window"),
        )
        val lines = listOf("✗ Water the plants", "✓ Quiet", "Brightness: 70%", "Dish: Cake", "Remark: Window")
        assertEquals(lines, card.changes(changed))
        assertEquals("Move it\n\nChanges:\n✗ Water the plants", card.composed("Move it", own + ("task.0" to InputValue.Tick(false)), "Changes:"))
        assertEquals("Changes:\n" + lines.joinToString("\n"), card.composed("", changed, "Changes:"))
    }

    private val stepper = CardNode.Stepper("servings", "Portionen", 1, 3, 1, listOf("1 Glas", "2 Gläser", "3 Gläser"))

    @Test
    fun anAmountGoesByItsStepper() {
        val portion = Portion("servings", listOf("500", "1", "1½"), listOf("g", "kg", ""))
        assertEquals(
            listOf(Amount("500", "g"), Amount("1", "kg"), Amount("1½", null)),
            (1L..3L).map { portion.at(stepper, it) },
        )
        val fixed = Portion(null, listOf("etwas"))
        assertEquals(listOf(Amount("etwas", null)), (1L..3L).map { fixed.at(stepper, it) }.distinct())
        assertEquals("the stepper is gone", Amount("500", "g"), portion.at(null, 0))
        assertNull(portion.at(stepper, 9))
    }

    @Test
    fun aStepperStaysInItsRangeAndSaysItInWords() {
        assertTrue(stepper.accepts(InputValue.Level(3)))
        for (value in listOf(InputValue.Level(0), InputValue.Level(4), InputValue.Tick(true))) {
            assertFalse("$value", stepper.accepts(value))
        }
        assertEquals(InputValue.Level(3), stepper.copy(value = 9).initialValue())
        assertEquals("Portionen: 2 Gläser", stepper.changeText(InputValue.Level(2)))
        assertEquals("a text is missing", "3", stepper.copy(texts = listOf("1 Glas")).textOf(3))
    }

    @Test
    fun aChangeIsOneLine() {
        val node = CardNode.Field("f", "First\n name", "", null)
        assertEquals("First name: Ada L.", node.changeText(InputValue.Text(" Ada\u00A0 L. ")))
        assertEquals("Brightness: 70 lx", slider.copy(unit = "lx").changeText(InputValue.Level(70)))
    }

    @Test
    fun whatHasAnActionIsNoChange() {
        val action = CardAction.Host("hue.set")
        val lamp = Card("Lamp", isActive = true, children = listOf(CardNode.Toggle("lamp", "Lamp", false, action)))
        assertEquals("Hello", lamp.composed("Hello", mapOf("lamp" to InputValue.Tick(true)), "Changes:"))
    }
}
