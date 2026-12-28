package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Test

class CardChangesTest {
    private val inputs = CardInputs()

    private val plan = widget("plan", tick("task.0", "Water the plants"), tick("task.1", "Pay the rent", isOn = true))

    private fun widget(id: String, vararg children: String, state: String = "active", group: String? = null) = WidgetSpec(
        id = id,
        kind = "day_plan",
        title = "Plan",
        view = Json.parseToJsonElement(
            """{"title":"Plan","state":"$state","group":${group?.let { "\"$it\"" }},"children":[${children.joinToString(",")}]}""",
        ),
    )

    private fun tick(name: String, title: String, isOn: Boolean = false, more: String = "") =
        """{"type":"item","name":"$name","title":"$title","checked":$isOn$more}"""

    private fun CardChanges.lines(text: String = "") = waiting(text).map { it.line }

    private fun CardChanges.arrives(text: String): String = messageOf(text).also { it.settle(isAccepted = true) }.text

    private fun shown(vararg answers: Pair<Long, WidgetSpec>) = CardChanges(inputs, answers.map { (id, card) -> id to listOf(card) })

    private fun set(turnId: Long, widget: WidgetSpec, name: String, value: InputValue) {
        val card = Card.of(widget.view)!!
        var control: CardNode.Control? = null
        card.walk { if (it is CardNode.Control && it.name == name) control = it }
        inputs.set(CardKey(turnId, widget.id), card, control!!, value)
    }

    private fun tick(turnId: Long, widget: WidgetSpec, name: String, isOn: Boolean) = set(turnId, widget, name, InputValue.Tick(isOn))

    @Test
    fun changesGoBelowTheMessageOnce() {
        val changes = shown(1L to plan)
        assertEquals("nothing changed", "Fine", changes.messageOf("Fine").text)
        tick(1, plan, "task.1", false)
        tick(1, plan, "task.0", true)
        assertEquals(listOf("✓ Water the plants", "✗ Pay the rent"), changes.lines())
        assertEquals(
            "Fine\n\nChanges on the card:\n✓ Water the plants\n✗ Pay the rent",
            changes.arrives("Fine"),
        )
        assertEquals(emptyList<String>(), changes.lines())
        assertEquals("said once", "And?", changes.arrives("And?"))
    }

    @Test
    fun aStepperIsToldInTheWordsItShows() {
        val drink = widget(
            "drink",
            """{"type":"stepper","name":"servings","label":"Portionen","min":1,"max":2,"value":1,"texts":["1 Glas","2 Gläser"]}""",
            tick("ingredient.0", "Gin"),
        )
        set(1, drink, "servings", InputValue.Level(2))
        assertEquals(listOf("Portionen: 2 Gläser"), shown(1L to drink).lines())
        set(1, drink, "servings", InputValue.Level(1))
        assertEquals(emptyList<String>(), shown(1L to drink).lines())
    }

    @Test
    fun whatIsChangedBackAfterItWasToldIsToldAgain() {
        val changes = shown(1L to plan)
        tick(1, plan, "task.0", true)
        tick(1, plan, "task.0", false)
        assertEquals("changed back before", emptyList<String>(), changes.lines())
        tick(1, plan, "task.0", true)
        changes.arrives("Fine")
        tick(1, plan, "task.0", false)
        assertEquals(listOf("✗ Water the plants"), changes.lines())
        tick(1, plan, "task.0", true)
        assertEquals("as it was told", emptyList<String>(), changes.lines())
    }

    @Test
    fun whatIsLeftOutCountsAgainOnceItIsChanged() {
        val changes = shown(1L to plan)
        tick(1, plan, "task.0", true)
        changes.leave("")
        assertEquals(emptyList<String>(), changes.lines())
        assertEquals("Fine", changes.messageOf("Fine").text)
        assertEquals("the card keeps it", InputValue.Tick(true), inputs.values(CardKey(1, "plan"), Card.of(plan.view)!!)["task.0"])
        tick(1, plan, "task.0", false)
        tick(1, plan, "task.0", true)
        assertEquals(listOf("✓ Water the plants"), changes.lines())
    }

    @Test
    fun whatStandsInTheMessageIsNotSaidTwice() {
        val changes = shown(1L to plan)
        tick(1, plan, "task.0", true)
        tick(1, plan, "task.1", false)
        val text = "Changes on the card:\n  ✓ Water the plants "
        assertEquals(listOf("✗ Pay the rent"), changes.lines(text))
        assertEquals("only a part of a word", 2, changes.lines("✓ Water the plantsman").size)
        changes.leave(text)
        val written = "✓ Water the plants but not before noon"
        assertEquals(written, changes.messageOf(written).text)
        assertEquals("told by the text", emptyList<String>(), changes.lines())
    }

    @Test
    fun theNewestCardThatHasSomethingIsMeant() {
        val old = widget("old", tick("a", "Call Ada"))
        val empty = widget("empty")
        val changes = shown(1L to old, 2L to plan, 3L to empty)
        tick(1, old, "a", true)
        assertEquals(listOf("✓ Call Ada"), changes.lines())
        tick(2, plan, "task.0", true)
        assertEquals(listOf("✓ Water the plants"), changes.lines())
        changes.arrives("Fine")
        assertEquals("still to be said", listOf("✓ Call Ada"), changes.lines())
    }

    @Test
    fun aCardThatCannotBeUsedSaysNothing() {
        fun version(id: String, state: String) = widget(id, tick("a", "Call Ada"), state = state, group = "day_plan")
        val card = version("a", "active")
        tick(1, card, "a", true)
        assertEquals(1, shown(1L to card).lines().size)
        assertEquals("done", emptyList<String>(), shown(1L to version("a", "done")).lines())
        assertEquals("replaced", emptyList<String>(), shown(1L to card, 2L to version("b", "active")).lines())
        assertEquals("the live copy counts", emptyList<String>(), shown(1L to card, 1L to version("a", "done")).lines())
        assertEquals("gone", emptyList<String>(), shown().lines())
        val broken = card.copy(view = Json.parseToJsonElement("[]"))
        assertEquals("no card", emptyList<String>(), shown(1L to broken).lines())
    }

    @Test
    fun anInputWithAnActionSpeaksForItself() {
        val action = ""","action":{"type":"host","id":"tasks.tick"}"""
        val card = widget("a", tick("a", "Call Ada", more = action), tick("b", "Pay the rent"))
        tick(1, card, "a", true)
        assertEquals(emptyList<String>(), shown(1L to card).lines())
        tick(1, card, "b", true)
        assertEquals(listOf("✓ Pay the rent"), shown(1L to card).lines())
    }

    @Test
    fun aMessageThatDidNotArriveHasToldNothing() {
        val changes = shown(1L to plan)
        tick(1, plan, "task.0", true)
        changes.messageOf("Fine").settle(isAccepted = true)
        tick(1, plan, "task.0", false)
        val lost = changes.messageOf("✗ Water the plants")
        assertEquals("on its way", emptyList<String>(), changes.lines())
        lost.settle(isAccepted = false)
        assertEquals("what was told before is known", listOf("✗ Water the plants"), changes.lines())
    }

    @Test
    fun whatIsOnItsWayIsNotSaved() {
        fun restored() = CardChanges(CardInputs().apply { restore(inputs.save()!!) }, listOf(1L to listOf(plan))).lines()
        tick(1, plan, "task.0", true)
        val sent = shown(1L to plan).messageOf("Fine")
        assertEquals("the process ends before it arrives", listOf("✓ Water the plants"), restored())
        sent.settle(isAccepted = true)
        assertEquals(emptyList<String>(), restored())
    }

    @Test
    fun theNextMessageTellsWhatTheOneThatItCancelsDid() {
        tick(1, plan, "task.0", true)
        val first = shown(1L to plan).messageOf("Fine")
        val next = shown(1L to plan).messageOf("Again")
        assertEquals("Again\n\nChanges on the card:\n✓ Water the plants", next.text)
        first.settle(isAccepted = false)
        assertEquals("it is about the next one now", emptyList<String>(), shown(1L to plan).lines())
        next.settle(isAccepted = true)
        assertEquals(emptyList<String>(), shown(1L to plan).lines())
    }

    @Test
    fun aRetryOfAMessageThatIsStillOnItsWayTellsToo() {
        tick(1, plan, "task.0", true)
        val first = shown(1L to plan).messageOf("Fine")
        val again = shown(1L to plan).messageOfOnly(first.text)
        first.settle(isAccepted = false)
        again.settle(isAccepted = true)
        assertEquals(emptyList<String>(), shown(1L to plan).lines())
    }

    @Test
    fun whatTwoLostMessagesSaidIsNotKnown() {
        val changes = shown(1L to plan)
        tick(1, plan, "task.0", true)
        val first = changes.messageOf("Fine")
        tick(1, plan, "task.0", false)
        assertEquals("changed back while it is on its way", listOf("✗ Water the plants"), changes.lines())
        val second = changes.messageOf("No")
        first.settle(isAccepted = false)
        second.settle(isAccepted = false)
        tick(1, plan, "task.0", true)
        assertEquals(listOf("✓ Water the plants"), changes.lines())
    }

    @Test
    fun anotherServerHearsNothingOfWhatIsOnItsWay() {
        tick(1, plan, "task.0", true)
        val sent = shown(1L to plan).messageOf("Fine")
        inputs.clear()
        sent.settle(isAccepted = true)
        tick(1, plan, "task.0", true)
        assertEquals(listOf("✓ Water the plants"), shown(1L to plan).lines())
    }

    @Test
    fun aMessageThatNobodyCanAddToTellsOnlyWhatStandsInIt() {
        val changes = shown(1L to plan)
        tick(1, plan, "task.0", true)
        tick(1, plan, "task.1", false)
        val text = "Fine\n\nChanges on the card:\n✓ Water the plants"
        assertEquals(text, changes.messageOfOnly(text).text)
        assertEquals(listOf("✗ Pay the rent"), changes.lines())
    }

    @Test
    fun whatWasToldIsForgottenWithWhatItWasAbout() {
        val key = CardKey(1, "plan")
        fun replace(widget: WidgetSpec): CardChanges {
            inputs.onCard(key, Card.of(widget.view)!!)
            return shown(1L to widget)
        }
        fun tell() {
            replace(plan)
            tick(1, plan, "task.0", true)
            shown(1L to plan).arrives("Fine")
        }
        tell()
        val sameAgain = widget("plan", tick("task.0", "Water the plants"), tick("task.1", "Something else"))
        assertEquals("known still", emptyList<String>(), replace(sameAgain).lines())

        val ticked = widget("plan", tick("task.0", "Water the plants", isOn = true))
        tick(1, ticked, "task.0", false)
        assertEquals("another value", listOf("✗ Water the plants"), replace(ticked).lines())

        val other = widget("plan", tick("task.0", "Call Ada"))
        replace(plan)
        tell()
        tick(1, other, "task.0", true)
        assertEquals("another row", listOf("✓ Call Ada"), replace(other).lines())
        assertEquals("not remembered for later", emptyList<String>(), replace(plan).lines())
    }

    @Test
    fun aNewCopyOfACardCountsBeforeItWasLookedAt() {
        val key = CardKey(1, "plan")
        tick(1, plan, "task.0", true)
        shown(1L to plan).arrives("Fine")
        val done = widget("plan", tick("task.0", "Water the plants"), state = "done")
        assertEquals("done", 0, inputs.untold(key, Card.of(done.view)!!).size)
        val other = widget("plan", tick("task.0", "Call Ada"))
        tick(1, other, "task.0", true)
        assertEquals("another row", listOf("✓ Call Ada"), shown(1L to other).lines())
    }

    @Test
    fun whatWasToldAndLeftOutIsSaved() {
        tick(1, plan, "task.0", true)
        shown(1L to plan).arrives("Fine")
        tick(1, plan, "task.1", false)
        shown(1L to plan).leave("")
        val restored = CardInputs().apply { restore(inputs.save()!!) }
        assertEquals(emptyList<String>(), CardChanges(restored, listOf(1L to listOf(plan))).lines())
        tick(1, plan, "task.0", false)
        val changedBack = CardInputs().apply { restore(inputs.save()!!) }
        assertEquals(listOf("✗ Water the plants"), CardChanges(changedBack, listOf(1L to listOf(plan))).lines())
    }
}
