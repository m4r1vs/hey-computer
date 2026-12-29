package io.github.m4r1vs.heycomputer.widget

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardInputsTest {
    private val key = CardKey(turnId = 7, cardId = "trip")

    private fun toggle(name: String, checked: Boolean) = CardNode.Toggle(name, name, checked, action = null)

    private fun field(value: String?) = CardNode.Field("remark", "Remark", value, action = null)

    private fun choice(vararg options: String) =
        card(CardNode.Choice("dish", "Dish", null, null, options.map { CardNode.Option(it, it) }))

    private fun card(vararg children: CardNode, isActive: Boolean = true) =
        Card("Trip", isActive = isActive, children = children.toList())

    private fun CardInputs.set(card: Card, name: String, value: InputValue, key: CardKey = this@CardInputsTest.key) =
        set(key, card, card.children.filterIsInstance<CardNode.Control>().single { it.name == name }, value)

    private fun tick(isOn: Boolean) = InputValue.Tick(isOn)

    private fun text(text: String) = InputValue.Text(text)

    @Test
    fun whatTheReaderChangedStandsInTheOthersPlace() {
        val inputs = CardInputs()
        val card = card(toggle("a", false), toggle("b", true), field(null))
        assertEquals(card.initialValues(), inputs.values(key, card))
        inputs.set(card, "a", tick(true))
        inputs.set(card, "remark", text("Window"))
        assertEquals(mapOf("a" to tick(true), "b" to tick(true), "remark" to text("Window")), inputs.values(key, card))
        assertEquals("another turn", card.initialValues(), inputs.values(key.copy(turnId = 8), card))
    }

    @Test
    fun aCopyThatChangedNothingTakesNothingBack() {
        val inputs = CardInputs()
        val card = card(toggle("a", false), toggle("b", false))
        inputs.set(card, "a", tick(true))
        val again = card(toggle("a", false), toggle("b", true), toggle("c", false))
        inputs.onCard(key, again)
        assertEquals(mapOf("a" to tick(true), "b" to tick(true), "c" to tick(false)), inputs.values(key, again))
    }

    @Test
    fun whatTheDaemonChangedWinsForGood() {
        val inputs = CardInputs()
        val card = card(field("one"))
        inputs.set(card, "remark", text("mine"))
        val changed = card(field("two"))
        assertEquals(text("two"), inputs.values(key, changed)["remark"])
        inputs.onCard(key, changed)
        inputs.onCard(key, card)
        assertEquals("the old value again", text("one"), inputs.values(key, card)["remark"])
    }

    @Test
    fun aCardThatIsDoneShowsWhatTheDaemonSays() {
        val inputs = CardInputs()
        val card = card(toggle("a", false))
        inputs.set(card, "a", tick(true))
        val done = card(toggle("a", false), isActive = false)
        assertEquals(tick(false), inputs.values(key, done)["a"])
        inputs.set(done, "a", tick(true))
        inputs.onCard(key, done)
        assertEquals(tick(false), inputs.values(key, card)["a"])
        assertNull(inputs.save())
    }

    @Test
    fun aValueTheCardNoLongerOffersIsGone() {
        val inputs = CardInputs()
        inputs.set(choice("soup", "salad"), "dish", text("salad"))
        assertEquals(mapOf("dish" to text("salad")), inputs.values(key, choice("soup", "salad")))
        assertEquals(emptyMap<String, InputValue>(), inputs.values(key, choice("soup")))
        assertEquals("other options", emptyMap<String, InputValue>(), inputs.values(key, choice("salad")))
        inputs.set(choice("soup"), "dish", text("cake"))
        assertEquals("refused", text("salad"), inputs.values(key, choice("soup", "salad"))["dish"])
    }

    @Test
    fun aTickBelongsToTheWordsItWasGivenFor() {
        fun plan(title: String, step: String, meta: String? = null) = card(
            CardNode.Item(
                title,
                meta = meta,
                name = "task.0",
                checked = false,
                children = listOf(CardNode.Text(step, TextRole.NOTE, Tone.NEUTRAL)),
            ),
        )
        val inputs = CardInputs()
        inputs.set(plan("Water the plants", "Twice"), "task.0", tick(true))
        assertEquals(tick(true), inputs.values(key, plan("Water the plants", "Twice"))["task.0"])
        for (other in listOf(plan("Pay the rent", "Twice"), plan("Water the plants", "Once"), plan("Water the plants", "Twice", "9:00"))) {
            assertEquals(tick(false), inputs.values(key, other)["task.0"])
        }
    }

    @Test
    fun savedAndRestoredInANewProcess() {
        val inputs = CardInputs()
        val card = card(toggle("a", false), field("one"), *choice("soup").children.toTypedArray())
        inputs.set(card, "a", tick(true))
        inputs.set(card, "remark", text("„mine“ \"\\ 🚀"))
        inputs.set(card, "dish", text("soup"))
        inputs.setOpen(key, "More", true)
        val restored = CardInputs().apply { restore(inputs.save()!!) }
        assertEquals(inputs.values(key, card), restored.values(key, card))
        assertEquals(text("„mine“ \"\\ 🚀"), restored.values(key, card)["remark"])
        assertEquals(true, restored.isOpen(key, "More"))
        assertNull(restored.isOpen(key, "Less"))
        assertEquals("still overruled", text("two"), restored.values(key, card(field("two")))["remark"])
    }

    @Test
    fun whatIsLookedAtIsSavedAsWell() {
        val inputs = CardInputs()
        val day = Pick(0, 3, "Do 14")
        inputs.setPick(key, "day", day)
        inputs.setPick(key, "point", Pick(1, 2, "21"))
        inputs.setPick(key, "point", null)
        val restored = CardInputs().apply { restore(inputs.save()!!) }
        assertEquals(day, restored.pick(key, "day"))
        assertNull(restored.pick(key, "point"))
        restored.setPick(key, "day", null)
        assertNull("nothing is left to save", restored.save())
    }

    /** A rotation restores into the store that lived on, and what it holds is newer. */
    @Test
    fun aStoreInUseIsNotRestored() {
        val inputs = CardInputs()
        val card = card(toggle("a", false))
        inputs.set(card, "a", tick(true))
        val old = inputs.save()!!
        inputs.set(card, "a", tick(false))
        inputs.restore(old)
        assertEquals(tick(false), inputs.values(key, card)["a"])

        val cleared = CardInputs().apply { clear() }
        cleared.restore(old)
        assertEquals("of another server", tick(false), cleared.values(key, card)["a"])
    }

    @Test
    fun brokenSavedStateIsNothing() {
        for (saved in listOf("", "{}", "[{}]", "[{\"turn\":1,\"card\":\"a\",\"edits\":{\"a\":{}}}]")) {
            assertNull(saved, CardInputs().apply { restore(saved) }.save())
        }
    }

    @Test
    fun onlyTheCardsChangedLastAreSaved() {
        val inputs = CardInputs()
        val card = card(field(null))
        val long = text("x".repeat(MAX_FIELD_CHARACTERS))
        for (turn in 1L..100L) inputs.set(card, "remark", long, CardKey(turn, "trip"))
        inputs.set(card, "remark", text("first again"), CardKey(1, "trip"))
        val saved = inputs.save()!!
        assertTrue("${saved.length}", saved.length * 2 <= CardInputs.MAX_SAVED_BYTES)

        val restored = CardInputs().apply { restore(saved) }
        val kept = (1L..100L).filter { restored.values(CardKey(it, "trip"), card)["remark"] != text("") }
        assertEquals(listOf(1L) + (100L - kept.size + 2..100L), kept)
        assertTrue("$kept", kept.size > 10)
        assertEquals("the same order again", saved, restored.save())
    }
}
