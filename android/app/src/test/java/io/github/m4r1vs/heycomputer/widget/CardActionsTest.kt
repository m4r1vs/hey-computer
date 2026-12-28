package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CardActionsTest {
    private val key = CardKey(7, "plan")
    private val widget = WidgetSpec(id = "plan", kind = "day_plan", title = "Plan", rev = "abc")
    private val confirm = CardNode.Button("confirm", "Activate plan", Tone.ACCENT, null, CardAction.Host("a", sends = true))
    private val draft = confirm.copy(name = "draft")
    private val lamp = CardNode.Toggle("lamp", "Lamp", false, CardAction.Host("hue.set"))
    private val card = Card("Plan", isActive = true, children = listOf(lamp, confirm, draft))

    private val inputs = CardInputs()
    private val calls = mutableListOf<CardCall>()
    private var answer = CompletableDeferred<Reply.WidgetActionResult?>()
    private var ids = 0
    private val refreshed = mutableListOf<Long>()
    private val actions = CardActions(
        CoroutineScope(Job() + Dispatchers.Unconfined),
        inputs,
        newId = { "id-${ids++}" },
        refresh = { refreshed += it },
    ) {
        calls += it
        answer.await()
    }

    private fun press(control: CardNode.Control, before: Before? = null) =
        actions.run(key, 3, widget, card, control, before)

    private fun switchLamp() {
        inputs.set(key, card, lamp, InputValue.Tick(true))
        press(lamp, before = Before(InputValue.Tick(false)))
    }

    private fun lampIsOn() = inputs.values(key, card)["lamp"] == InputValue.Tick(true)

    @Test
    fun itSendsWhatTheReaderSees() {
        inputs.set(key, card, lamp, InputValue.Tick(true))
        press(confirm)
        val call = calls.single()
        assertEquals("Activate plan", call.label)
        assertEquals(3L, call.conversationId)
        assertEquals(7L, call.request.turnId)
        assertEquals("abc", call.request.rev)
        assertEquals("confirm", call.request.control)
        assertEquals(mapOf("lamp" to JsonPrimitive(true)), call.request.values)
    }

    @Test
    fun aSecondPressSendsNothing() {
        press(confirm)
        press(confirm)
        press(draft)
        assertEquals(1, calls.size)
        assertTrue(actions.isPending(key, "confirm"))
        assertTrue(actions.isStarting)
        assertTrue(actions.isHeld(key))
        assertFalse(actions.isHeld(CardKey(8, "plan")))
        switchLamp()
        assertEquals("that starts no turn", 2, calls.size)
        answer.complete(null)
        assertFalse(actions.isStarting)
        assertFalse(actions.isPending(key, "confirm"))
        assertNull(actions.notice(key))
    }

    @Test
    fun whatIsRefusedGoesBackAndSaysWhy() {
        switchLamp()
        assertTrue(lampIsOn())
        answer.complete(Reply.WidgetActionResult(outcome = "refused", reason = "changed", message = "Look again."))
        assertFalse(lampIsOn())
        assertEquals(CardNotice("lamp", "Look again.", isError = true), actions.notice(key))
    }

    @Test
    fun aRefusedChoiceHoldsNothingAgain() {
        val scene = CardNode.Choice(
            "scene", "Scene", null, CardAction.Host("hue.scene"),
            listOf(CardNode.Option("a", "Relax"), CardNode.Option("b", "Focus")),
        )
        val card = card.copy(children = listOf(scene, confirm))
        inputs.set(key, card, scene, InputValue.Text("a"))
        actions.run(key, 3, widget, card, scene, Before(null))
        assertEquals(InputValue.Text("a"), inputs.values(key, card)["scene"])
        answer.complete(Reply.WidgetActionResult(outcome = "refused", message = "No."))
        assertNull(inputs.values(key, card)["scene"])
    }

    @Test
    fun anUnknownOutcomeIsAFailure() {
        switchLamp()
        answer.complete(Reply.WidgetActionResult(outcome = "postponed"))
        assertFalse(lampIsOn())
        assertTrue(actions.notice(key)!!.isError)
    }

    @Test
    fun busyIsNoDefiniteAnswer() {
        fun refuse(reason: String) {
            answer.complete(Reply.WidgetActionResult(outcome = "refused", reason = reason, message = "No."))
            answer = CompletableDeferred()
        }
        press(confirm)
        refuse("busy")
        press(confirm)
        assertEquals("id-0", calls.last().request.actionId)
        refuse("changed")
        press(confirm)
        assertEquals("id-1", calls.last().request.actionId)
    }

    /** Else the daemon takes the third for the first, says that it is done, and the lamp stays off. */
    @Test
    fun anotherPressForgetsTheOneBefore() {
        fun turn(isOn: Boolean) {
            inputs.set(key, card, lamp, InputValue.Tick(isOn))
            press(lamp, before = Before(InputValue.Tick(!isOn)))
        }
        turn(true)
        answer.completeExceptionally(CardActionException("No connection", isAnswerLost = true))
        answer = CompletableDeferred(Reply.WidgetActionResult(outcome = "done"))
        turn(false)
        turn(true)
        assertEquals(listOf("id-0", "id-1", "id-2"), calls.map { it.request.actionId })
        assertTrue(lampIsOn())
    }

    @Test
    fun whatWasSentLeavesItsField() {
        val field = CardNode.Field("add", "Quick add", null, CardAction.Host("journal.add"))
        val card = card.copy(children = listOf(field))
        fun send(outcome: String, meanwhile: String? = null): InputValue? {
            inputs.set(key, card, field, InputValue.Text("Buy milk"))
            actions.run(key, 3, widget, card, field, before = null)
            meanwhile?.let { inputs.set(key, card, field, InputValue.Text(it)) }
            answer.complete(Reply.WidgetActionResult(outcome = outcome))
            answer = CompletableDeferred()
            return inputs.values(key, card)["add"]
        }
        assertEquals("it was not added", InputValue.Text("Buy milk"), send("failed"))
        assertEquals(InputValue.Text(""), send("done"))
        assertEquals(InputValue.Text("Buy bread"), send("done", meanwhile = "Buy bread"))
    }

    /** The card does not change with the lamp, so what it says may be out of date. */
    @Test
    fun aFailureGoesBackToWhatWorkedLast() {
        val shown = inputs.values(key, card).getValue("lamp") as InputValue.Tick
        fun turn(isOn: Boolean, outcome: String) {
            inputs.set(key, card, lamp, InputValue.Tick(isOn))
            press(lamp, before = Before(InputValue.Tick(!isOn)))
            answer.complete(Reply.WidgetActionResult(outcome = outcome))
            answer = CompletableDeferred()
        }
        turn(!shown.isOn, "done")
        turn(shown.isOn, "failed")
        inputs.onCard(key, card)
        assertEquals(!shown.isOn, lampIsOn())
    }

    @Test
    fun whatIsDoneStays() {
        switchLamp()
        answer.complete(Reply.WidgetActionResult(outcome = "done"))
        assertTrue(lampIsOn())
        assertNull(actions.notice(key))
    }

    @Test
    fun onlyThePressWhoseAnswerWasLostIsRepeated() {
        fun fail(isAnswerLost: Boolean) {
            answer.completeExceptionally(CardActionException("No connection", isAnswerLost))
            answer = CompletableDeferred()
        }
        switchLamp()
        fail(isAnswerLost = true)
        assertFalse(lampIsOn())
        assertEquals("nobody knows what the daemon has done", listOf(7L), refreshed)
        switchLamp()
        assertEquals("id-0", calls.last().request.actionId)
        fail(isAnswerLost = false)
        assertEquals(1, refreshed.size)
        switchLamp()
        assertEquals("id-1", calls.last().request.actionId)
        fail(isAnswerLost = true)
        press(lamp)
        assertEquals("other values are another press", "id-2", calls.last().request.actionId)
    }

    /** The daemon gets all values with the press, but not if it refuses. */
    @Test
    fun aPressThatStartsATurnTellsTheChanges() {
        val task = CardNode.Item("Water the plants", name = "task.0", checked = false)
        val card = card.copy(children = listOf(task, lamp, confirm))
        fun untoldAfter(control: CardNode.Control, reply: Reply.WidgetActionResult?): Int {
            answer = CompletableDeferred()
            actions.run(key, 3, widget, card, control, null)
            answer.complete(reply)
            return inputs.untold(key, card).size
        }
        inputs.set(key, card, task, InputValue.Tick(true))
        assertEquals("refused", 1, untoldAfter(confirm, Reply.WidgetActionResult(outcome = "refused")))
        assertEquals("only about itself", 1, untoldAfter(lamp, Reply.WidgetActionResult(outcome = "done")))
        assertEquals("a turn has started", 0, untoldAfter(confirm, null))
    }
}
