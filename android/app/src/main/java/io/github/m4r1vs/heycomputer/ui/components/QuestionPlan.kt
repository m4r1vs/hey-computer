package io.github.m4r1vs.heycomputer.ui.components

import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind

/** What the card of a question does next. */
internal enum class QuestionMove { ASK, CONFIRM, GIVE_BACK, LEAVE }

/**
 * Turns what the server says about its question into moves of the card. It never relies on having seen
 * each state in between: two of them that follow at once are drawn as one.
 */
internal class QuestionPlan(shown: PendingQuestion? = null) {
    private enum class Phase { OPEN, SENT, TAKEN }

    /** The question of the card, also while its answer is on its way and is being confirmed. */
    var shown: PendingQuestion? = shown
        private set

    /** Asked while the answer to [shown] is still being confirmed. */
    var next: PendingQuestion? = null
        private set

    private var phase = Phase.OPEN
    private var isSubmitting = false

    /** Sent, but the host is not sending and the question stays: it was refused, or never left the phone. */
    val isUnheard: Boolean get() = phase == Phase.SENT && !isSubmitting

    /** @param isLost the answer from here came too late: another one counts, or none. */
    fun see(question: PendingQuestion?, isSubmitting: Boolean, isLost: Boolean = false): QuestionMove? {
        this.isSubmitting = isSubmitting
        return when {
            phase == Phase.TAKEN -> {
                next = question
                null
            }

            question == shown -> null

            phase == Phase.SENT && !isLost -> {
                phase = Phase.TAKEN
                next = question
                QuestionMove.CONFIRM
            }

            else -> show(question)
        }
    }

    /** Whether it may be sent: a second tap is no second answer. */
    fun send(): Boolean {
        if (shown == null || phase != Phase.OPEN || isSubmitting) return false
        phase = Phase.SENT
        return true
    }

    /** After the time in which the host would have noticed that the answer is on its way, or was taken. */
    fun giveBack(): QuestionMove? {
        if (!isUnheard) return null
        phase = Phase.OPEN
        return QuestionMove.GIVE_BACK
    }

    fun confirmed(): QuestionMove? {
        if (phase != Phase.TAKEN) return null
        return show(next)
    }

    private fun show(question: PendingQuestion?): QuestionMove {
        shown = question
        next = null
        phase = Phase.OPEN
        return if (question == null) QuestionMove.LEAVE else QuestionMove.ASK
    }
}

/**
 * The [notes] of a turn with the answers to its questions. The server lists one only once the turn is loaded
 * anew, so until then it comes from [answeredHere].
 */
internal fun withAnswers(notes: List<StatusNote>, answeredHere: List<StatusNote>): List<StatusNote> {
    val known = notes.filter(StatusNote::isSettledQuestion).map(StatusNote::text)
    val own = answeredHere.filter { it.text !in known }
    val asked = own.map(StatusNote::text)
    return notes.filterNot { it.kind == StatusNoteKind.QUESTION && it.answer.isNullOrBlank() && it.text in asked } + own
}

internal val StatusNote.isSettledQuestion: Boolean
    get() = kind == StatusNoteKind.QUESTION && !answer.isNullOrBlank()

/** "yes" goes over the wire, "Yes" is what was tapped. */
internal fun answerLabel(answer: String): String = when (answer.trim().lowercase()) {
    YES -> SharedCopy.shared.turn.yes
    NO -> SharedCopy.shared.turn.no
    else -> answer.trim()
}

/** More than four lines at the size of a headline would push the buttons away from the thumb. */
internal fun isTooLongForHeadline(question: String): Boolean = question.length > HEADLINE_LETTERS

internal const val YES = "yes"
internal const val NO = "no"
private const val HEADLINE_LETTERS = 110
