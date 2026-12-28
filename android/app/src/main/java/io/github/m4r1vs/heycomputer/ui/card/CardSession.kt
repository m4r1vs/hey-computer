package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import io.github.m4r1vs.heycomputer.widget.Access
import io.github.m4r1vs.heycomputer.widget.Amount
import io.github.m4r1vs.heycomputer.widget.Before
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardAbilities
import io.github.m4r1vs.heycomputer.widget.CardAction
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardNotice
import io.github.m4r1vs.heycomputer.widget.CardRoom
import io.github.m4r1vs.heycomputer.widget.CardState
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.widget.accessTo
import io.github.m4r1vs.heycomputer.widget.at
import io.github.m4r1vs.heycomputer.widget.canChange
import io.github.m4r1vs.heycomputer.widget.countText

/** A card while it is shown: what its inputs hold, and what happens when something is touched. */
@Stable
internal class CardSession(
    private val key: CardKey,
    private val card: Card,
    private val inputs: CardInputs,
    val state: CardState,
    private val abilities: CardAbilities,
    /** Of the rows. What lies behind the card decides which color can be told from it. */
    val container: Color,
    /** The name of the button with the most weight. */
    val filled: String?,
    /** Whether the daemon is at what a control asked for. */
    private val isPending: (CardNode.Control) -> Boolean,
    private val lastNotice: () -> CardNotice?,
    /** Runs what a control does. The inputs hold their new values already; the last one is what it held before. */
    private val onAction: (CardNode.Control, CardAction, Before?) -> Unit,
) {
    /** One for all inputs, or each of them would look through the whole card. */
    private val values by derivedStateOf { inputs.values(key, card) }

    @Composable
    fun value(control: CardNode.Control): InputValue? =
        remember(this, control.name) { derivedStateOf { values[control.name] } }.value

    @Composable
    fun countText(count: CardNode.Count): String =
        remember(this, count) { derivedStateOf { card.countText(count, values) } }.value

    private val steppers = buildMap { card.walk { if (it is CardNode.Stepper) put(it.name, it) } }

    /** How much of [item] there is, as the stepper that it goes by stands. */
    @Composable
    fun amountOf(item: CardNode.Item): Amount? = remember(this, item) {
        derivedStateOf {
            val stepper = item.portion?.of?.let(steppers::get)
            val level = (values[stepper?.name] as? InputValue.Level)?.level ?: stepper?.value ?: 0L
            item.portion?.at(stepper, level)
        }
    }.value

    /** What [control] holds this moment, for a handler. */
    fun held(control: CardNode.Control): InputValue? = values[control.name]

    fun canChange(control: CardNode.Control): Boolean = canChange(control, state, abilities) && !isPending(control)

    /** Whether the action of [control] can run now. */
    fun isReady(control: CardNode.Control): Boolean = accessTo(control.action) == Access.READY && !isPending(control)

    /** What came of the last thing that was done here. */
    val notice: CardNotice? get() = lastNotice()

    fun isWorking(button: CardNode.Button): Boolean = isPending(button)

    fun accessTo(action: CardAction?): Access = accessTo(action, state, abilities)

    /** For an input that acts at once, as soon as it is changed. */
    fun change(control: CardNode.Control, value: InputValue) {
        val before = Before(values[control.name])
        hold(control, value)
        run(control, before)
    }

    /** For one that acts only when it is sent. */
    fun hold(control: CardNode.Control, value: InputValue) {
        if (canChange(control)) inputs.set(key, card, control, value)
    }

    fun run(control: CardNode.Control, before: Before? = null) {
        val action = control.action ?: return
        if (isReady(control)) onAction(control, action, before)
    }

    /** For what is a link itself and no control. */
    fun open(item: CardNode.Item) {
        val action = CardAction.Url(item.url ?: return)
        if (accessTo(action) == Access.READY) onAction(item, action, null)
    }

    fun isOpen(name: String, atFirst: Boolean): Boolean = inputs.isOpen(key, name) ?: atFirst

    fun setOpen(name: String, isOpen: Boolean) = inputs.setOpen(key, name, isOpen)
}

internal val LocalCard = staticCompositionLocalOf<CardSession> { error("Not in a card") }

/** Of the card, the cell or the row that something is in. */
internal val LocalCardRoom = staticCompositionLocalOf<CardRoom> { error("Not in a card") }
