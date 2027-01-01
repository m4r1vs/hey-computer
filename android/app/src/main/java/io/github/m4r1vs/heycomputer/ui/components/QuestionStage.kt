package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.material3.MotionScheme
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.MotionDurationScale
import io.github.m4r1vs.heycomputer.data.ClearedQuestion
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** A value that starts and stops with a spring, and can be sent elsewhere on its way without a jolt. */
internal typealias Sprung = Animatable<Float, AnimationVector1D>

/** What is in the card for one [question], so that a next one starts afresh even when it cuts in. */
internal class QuestionCard(val question: PendingQuestion, isThere: Boolean = false, problem: String? = null) {
    val headline = Arrival(isThere)
    val actions = Arrival(isThere)

    /** How far the chosen button took the whole width. */
    val take: Sprung = Animatable(0f)

    /** The calm line in front of the answer while it is on its way, and how far it is bent into a check. */
    val wait: Sprung = Animatable(0f)
    val check: Sprung = Animatable(0f)
    var answer by mutableStateOf<String?>(null)

    /** Why the answer came back. */
    var problem by mutableStateOf(problem)
    /** Where it was written says what went wrong with it. */
    var isWritten = false

    val trouble: Sprung = Animatable(if (problem == null) 0f else 1f)

    /** Not before it can be read, so that a tap meant for what was there before is no answer. */
    val takesAnswer by derivedStateOf { answer == null && actions.alpha.value > 0.5f }

    class Arrival(isThere: Boolean) {
        val alpha: Sprung = Animatable(if (isThere) 1f else 0f)
        val rise: Sprung = Animatable(if (isThere) 1f else 0f)
    }
}

/**
 * One body that is either the shape on the thinking wave or the card of a question. [QuestionPlan] says
 * what it does; here is how. The springs only ever get new targets and are never cancelled, so each step
 * can cut into the one before and takes over its speed.
 *
 * A question that is there from the start has its card at once: it was not asked just now.
 */
internal class QuestionStage(
    private val scope: CoroutineScope,
    private val motion: MotionScheme,
    question: PendingQuestion?,
    /** Of an answer that failed while this was not on the screen. */
    problem: String? = null,
) {
    /** 1 while the wave runs, 0 while it rests: how fast it goes and how high it is. */
    val pace: Sprung = Animatable(if (question == null) 1f else 0f)
    val swell: Sprung = Animatable(if (question == null) 1f else 0f)

    /** 0 for the shape, 1 for the card. */
    val width: Sprung = Animatable(if (question == null) 0f else 1f)
    val height: Sprung = Animatable(if (question == null) 0f else 1f)
    val tint: Sprung = Animatable(if (question == null) 0f else 1f)
    val hop: Sprung = Animatable(0f)

    /** Drops that something threw up, from 0 to 1, and where across the wave. */
    val spray: Sprung = Animatable(1f)
    var sprayAt = 0f
        private set

    /** Where the shape is across the wave, for the next one. */
    var shapeAt = 0f

    /** From the height of the card before to that of the next one, which takes its place. */
    val swap: Sprung = Animatable(1f)
    var heightBefore = 0
        private set
    var cardHeight by mutableIntStateOf(0)

    var card by mutableStateOf(question?.let { QuestionCard(it, isThere = true, problem) })
        private set

    /** Also true for an answer that was sent before this was on the screen. */
    var isSubmitting by mutableStateOf(false)
        private set

    var onAnswer: (String) -> Unit = {}
    var onAnswered: (question: String, answer: String) -> Unit = { _, _ -> }
    var play: (HapticCue) -> Unit = {}
    var error: String? = null

    private val plan = QuestionPlan(question)
    private var hasNext by mutableStateOf(false)
    private var order: Job? = null
    private var refusal: Job? = null

    fun see(question: PendingQuestion?, isSubmitting: Boolean, cleared: ClearedQuestion? = null) {
        this.isSubmitting = isSubmitting
        val own = card?.answer?.trim()
        val isLost = cleared != null && cleared.question == plan.shown && own != null && cleared.answer.trim() != own
        when (plan.see(question, isSubmitting, isLost)) {
            QuestionMove.ASK -> ask()
            QuestionMove.CONFIRM -> confirm()
            QuestionMove.LEAVE -> leave()
            QuestionMove.GIVE_BACK, null -> Unit
        }
        hasNext = plan.next != null
        watch()
    }

    fun answer(text: String) {
        if (!answered(text)) return
        card?.isWritten = false
        onAnswer(text)
    }

    /** Shows [text] as the answer, which is on its way already. False if there is none to give now. */
    fun answered(text: String): Boolean {
        val card = card?.takeIf { it.takesAnswer && it.question == plan.shown } ?: return false
        if (!plan.send()) return false
        card.answer = text
        card.isWritten = true
        card.trouble.to(0f, motion.defaultSpatialSpec())
        inOrder {
            // It may be answered before all of it is there.
            card.arrive()
            width.to(1f, motion.defaultSpatialSpec())
            height.to(1f, motion.defaultSpatialSpec())
            card.take.to(1f, motion.defaultSpatialSpec())
            // Mostly it is taken before that, and the line bends at once.
            pause(WAIT_MS)
            card.wait.to(1f, motion.defaultSpatialSpec())
        }
        watch()
        return true
    }

    /** As the wave does at each new step of the turn. */
    fun hop() {
        if (card != null) return
        scope.launch { hop.animateTo(0f, spring(Look.jump.damping, Look.jump.stiffness), Look.jump.velocity) }
    }

    /** The shape falls into the water, goes under and comes up again. */
    fun splash() {
        if (card != null) return
        sprayAt = shapeAt
        scope.launch {
            spray.snapTo(0f)
            spray.animateTo(1f, tween(SPRAY_MS, easing = LinearEasing))
        }
        scope.launch { hop.animateTo(0f, spring(0.28f, 260f), -Look.jump.velocity) }
        scope.launch { swell.animateTo(1f, spring(0.22f, 90f), SPLASH) }
    }

    /** The host says that it is sending, or takes the question away, a moment after it got the answer. */
    private fun watch() {
        refusal?.cancel()
        if (!plan.isUnheard) return
        refusal = scope.launch {
            delay(GRACE_MS)
            if (plan.giveBack() != null) giveBack()
        }
    }

    private fun ask() = inOrder {
        val question = plan.shown ?: return@inOrder
        pace.to(0f, motion.defaultEffectsSpec())
        swell.to(0f, motion.defaultSpatialSpec())
        val new = QuestionCard(question)
        val old = card
        if (old == null) {
            // It is there from the start, so that to lay out its text does not cost a frame of the move.
            card = new
            pause(REST_MS)
        } else {
            old.fade()
            snapshotFlow { old.headline.alpha.value + old.actions.alpha.value }.first { it < 0.05f }
            heightBefore = cardHeight
            swap.snapTo(0f)
            card = new
            swap.to(1f, motion.defaultSpatialSpec())
        }
        tint.to(1f, motion.defaultEffectsSpec())
        // The one large move of a turn: at the default speed it is over before the eye has followed it.
        width.to(1f, motion.slowSpatialSpec())
        height.to(1f, motion.slowSpatialSpec())
        // Its edge is then past the first letter.
        snapshotFlow { minOf(width.value, height.value) }.first { it > 0.84f }
        new.headline.arrive()
        pause(STAGGER_MS)
        new.actions.arrive()
    }

    private fun confirm() = inOrder {
        val card = card ?: return@inOrder
        card.arrive()
        width.to(1f, motion.defaultSpatialSpec())
        height.to(1f, motion.defaultSpatialSpec())
        card.take.to(1f, motion.defaultSpatialSpec())
        if (card.wait.value == 0f) pause(CHECK_MS)
        card.check.to(1f, motion.slowSpatialSpec())
        play(HapticCue.LOCAL_ACTION_DONE)
        delay(CONFIRM_SHORT_MS)
        withTimeoutOrNull(CONFIRM_MS - CONFIRM_SHORT_MS) { snapshotFlow { hasNext }.first { it } }
        onAnswered(card.question.question, card.answer.orEmpty())
        when (plan.confirmed()) {
            QuestionMove.ASK -> ask()
            else -> leave()
        }
    }

    private fun giveBack() = inOrder {
        val card = card ?: return@inOrder
        if (!card.isWritten) {
            card.problem = error?.takeIf(String::isNotBlank) ?: SharedCopy.shared.composer.answerNotSent
            card.trouble.to(1f, motion.defaultSpatialSpec())
        }
        play(HapticCue.ERROR)
        card.wait.to(0f, motion.fastEffectsSpec())
        card.take.to(0f, motion.defaultSpatialSpec())
        // Until then the button is still the answer.
        snapshotFlow { card.take.value }.first { it < 0.1f }
        card.answer = null
    }

    private fun leave() = inOrder {
        val card = card
        if (card != null) {
            card.fade()
            // The edge of the card would else cut through text that can still be read.
            snapshotFlow { card.actions.alpha.value }.first { it < 0.3f }
        }
        width.to(0f, motion.defaultSpatialSpec())
        height.to(0f, motion.defaultSpatialSpec())
        snapshotFlow { height.value }.first { it < 0.5f }
        tint.to(0f, motion.slowEffectsSpec())
        snapshotFlow { height.value }.first { it < 0.08f }
        pace.to(1f, motion.slowSpatialSpec())
        swell.to(1f, motion.slowSpatialSpec())
        this@QuestionStage.card = null
        hop()
    }

    private fun QuestionCard.arrive() {
        headline.arrive()
        actions.arrive()
    }

    private fun QuestionCard.Arrival.arrive() {
        alpha.to(1f, motion.slowEffectsSpec())
        rise.to(1f, motion.defaultSpatialSpec())
    }

    private fun QuestionCard.fade() {
        headline.alpha.to(0f, motion.fastEffectsSpec())
        actions.alpha.to(0f, motion.fastEffectsSpec())
    }

    /** Only the waiting between the steps is cancelled by the next order. */
    private fun inOrder(steps: suspend CoroutineScope.() -> Unit) {
        order?.cancel()
        order = scope.launch(block = steps)
    }

    /** Runs on its own: cancelled together with an order, it would lose its speed. */
    private fun Sprung.to(target: Float, spec: FiniteAnimationSpec<Float>) {
        scope.launch { animateTo(target, spec) }
    }

    /** Part of a motion, unlike the time to read something. */
    private suspend fun pause(millis: Long) {
        if (scope.coroutineContext[MotionDurationScale]?.scaleFactor != 0f) delay(millis)
    }

    private companion object {
        /** Until the water is nearly flat. */
        const val REST_MS = 150L
        const val STAGGER_MS = 50L
        const val WAIT_MS = 200L
        const val CHECK_MS = 90L
        const val CONFIRM_MS = 480L

        /** When the next question is there already. */
        const val CONFIRM_SHORT_MS = 280L
        const val GRACE_MS = 150L
        const val SPRAY_MS = 520

        /** How fast the waves get higher. */
        const val SPLASH = 11f
    }
}

private val Look get() = TurnLook.shared.wave
