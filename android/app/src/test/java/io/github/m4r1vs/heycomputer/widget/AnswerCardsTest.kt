package io.github.m4r1vs.heycomputer.widget

import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Test

class AnswerCardsTest {
    private fun widget(id: String, group: String?) = WidgetSpec(
        id = id,
        kind = "day_plan",
        title = id,
        view = group?.let { buildJsonObject { put("group", it) } },
    )

    @Test
    fun ofOneGroupOnlyTheNewestIsLive() {
        val plan = widget("plan", "day_plan")
        assertEquals(emptySet<CardKey>(), replacedCards(listOf(1L to listOf(plan, widget("album", null)))))
        val turns = listOf(1L to listOf(plan), 2L to listOf(plan, widget("tasks", "tasks")), 3L to listOf(plan))
        assertEquals(setOf(CardKey(1, "plan"), CardKey(2, "plan")), replacedCards(turns))
    }

    @Test
    fun theLiveTurnAndItsRecordAreOne() {
        val turn = 1L to listOf(widget("plan", "day_plan"))
        assertEquals(emptySet<CardKey>(), replacedCards(listOf(turn, turn)))
    }

    @Test
    fun aViewThatIsNoCardHasNoGroup() {
        val broken = widget("a", null).copy(view = JsonNull)
        assertEquals(emptySet<CardKey>(), replacedCards(listOf(1L to listOf(broken), 2L to listOf(broken))))
    }

    @Test
    fun whatACardOffersIsAddedToADraftOnce() {
        assertEquals("Move it", withOffer("", "Move it"))
        assertEquals("Hello\nMove it", withOffer("Hello ", "Move it"))
        assertEquals("Hello\nMove it", withOffer("Hello\nMove it", "Move it"))
        assertEquals("Hello", withOffer("Hello", ""))
    }
}
