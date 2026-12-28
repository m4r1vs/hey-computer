package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardMessage
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.lang.reflect.Proxy
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What goes along with a message that is sent in an open thread. */
class ThreadChangesTest {
    private val inputs = CardInputs()
    private val plan = WidgetSpec(
        id = "plan",
        kind = "day_plan",
        title = "Plan",
        view = Json.parseToJsonElement(
            """{"title":"Plan","state":"active","children":[
                {"type":"item","name":"task.0","title":"Water the plants","checked":false}]}""",
        ),
    )
    private val turn = TurnRecord(
        id = 8L,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        conversationId = 5L,
        createdAtMs = 8L,
        request = "Plan my day",
        answer = "",
        widgets = listOf(plan),
    )

    private val asked = mutableListOf<List<Any?>>()
    private var settle: (Boolean) -> Unit = {}
    private val backend = Proxy.newProxyInstance(
        javaClass.classLoader,
        arrayOf(HeyComputerBackend::class.java),
    ) { _, method, args ->
        check(method.name == "startAsk")
        asked += args.take(5)
        @Suppress("UNCHECKED_CAST")
        settle = args[5] as (Boolean) -> Unit
    } as HeyComputerBackend

    private fun tick(turnId: Long) {
        val card = Card.of(plan.view)!!
        inputs.set(CardKey(turnId, "plan"), card, card.children.single() as CardNode.Control, InputValue.Tick(true))
    }

    private fun changes(live: Pair<Long, List<WidgetSpec>>? = null, isAsked: Boolean = false) =
        threadChanges(inputs, listOf(turn), live, isAsked)

    private fun waiting() = changes()!!.waiting("").map { it.line }

    private fun send(to: ThreadMessage) = backend.send(to, InputSource.TYPED) { changes()!!.messageOf("Fine") }

    @Test
    fun theAnswerToAQuestionIsNoMessage() {
        tick(8L)
        assertEquals(listOf("✓ Water the plants"), waiting())
        assertNull(changes(isAsked = true))
    }

    @Test
    fun theLiveTurnIsTheNewest() {
        tick(9L)
        assertEquals(emptyList<String>(), waiting())
        assertEquals(1, changes(live = 9L to listOf(plan))!!.waiting("").size)
    }

    @Test
    fun aMessageThatHasToWaitTellsNothing() {
        tick(8L)
        assertNull(send(ThreadMessage.NotYet()))
        assertEquals(emptyList<Any>(), asked)
        assertEquals(listOf("✓ Water the plants"), waiting())
    }

    @Test
    fun whatIsSentIsToldOnceItIsAccepted() {
        tick(8L)
        val text = "Fine\n\nChanges on the card:\n✓ Water the plants"
        assertEquals(text, send(ThreadMessage.Ask(8L))?.text)
        assertEquals(listOf(text, InputSource.TYPED, 8L, false, false), asked.last())
        settle(false)
        assertEquals("lost", listOf("✓ Water the plants"), waiting())

        val running = ActiveTurnSnapshot(turnId = 9L, conversationId = 5L, promptText = "And?")
        assertEquals(text, send(ThreadMessage.Nudge(running, 9L))?.text)
        assertEquals(listOf(text, InputSource.TYPED, 9L, false, true), asked.last())
        settle(true)
        assertEquals(emptyList<String>(), waiting())
    }

    @Test
    fun aNewConversationIsStarted() {
        backend.send(ThreadMessage.Ask(null), InputSource.VOICE) { CardMessage("Hi") }
        assertEquals(listOf("Hi", InputSource.VOICE, null, true, false), asked.single())
    }

    @Test
    fun theListKnowsTheChangesThatItWasMeasuredWith() {
        val dock = ComposerDock()
        val padding = AboveDock(16.dp, 12.dp, dock)
        dock.height = 100.dp
        assertEquals(108.dp, padding.calculateBottomPadding())
        // The bar is measured after the list.
        dock.height = 148.dp
        dock.changesHeight = 48.dp
        assertEquals(0.dp, padding.changesHeight)
        assertEquals(156.dp, padding.calculateBottomPadding())
        assertEquals(48.dp, padding.changesHeight)
    }
}
