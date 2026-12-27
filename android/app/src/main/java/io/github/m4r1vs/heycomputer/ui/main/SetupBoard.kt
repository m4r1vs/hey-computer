package io.github.m4r1vs.heycomputer.ui.main

/**
 * What the page shows of the checks: the ones that need the user, and the ones that are done.
 *
 * It follows the checks with two differences. A check without an answer stays where it was, so that a
 * reconnect or a second look at a permission moves nothing. And an open check that passes is [confirmed]
 * in its place first, until [settle] moves it to the finished ones.
 */
internal data class SetupBoard(
    val isEnrolled: Boolean = false,
    val open: List<SetupCheck> = emptyList(),
    val confirmed: Set<SetupCheckId> = emptySet(),
    /** The latest one first, so that it lands right under the header of the group. */
    val passed: List<SetupCheck> = emptyList(),
    /** Those that have never had an answer. */
    val checking: List<SetupCheck> = emptyList(),
) {
    /** All that is known is fine, and nothing is missing. */
    val isReady: Boolean get() = isEnrolled && open.isEmpty() && checking.isEmpty()

    /** Whether speech is among the [open] checks, and a download would help. */
    val needsSpeechDownload: Boolean
        get() = open.any { it.id == SetupCheckId.SPEECH_MODEL && it.id !in confirmed && it.action != null }

    fun update(isEnrolled: Boolean, checks: List<SetupCheck>): SetupBoard {
        if (!isEnrolled) return SetupBoard()
        val wasOpen = open.mapTo(mutableSetOf()) { it.id }
        val wasPassed = passed.map { it.id }
        val open = mutableListOf<SetupCheck>()
        val confirmed = mutableSetOf<SetupCheckId>()
        val passed = mutableListOf<SetupCheck>()
        val checking = mutableListOf<SetupCheck>()
        for (check in checks) {
            val id = check.id
            when (check.result) {
                CheckResult.OPEN -> open += check
                CheckResult.PASSED -> if (id in wasOpen) {
                    open += check
                    confirmed += id
                } else {
                    passed += check
                }
                CheckResult.CHECKING -> when (id) {
                    in wasOpen -> {
                        open += check
                        if (id in this.confirmed) confirmed += id
                    }
                    in wasPassed -> passed += check
                    else -> checking += check
                }
            }
        }
        // The known ones keep their places; a sort is stable.
        passed.sortBy { check -> wasPassed.indexOf(check.id).takeIf { it >= 0 } ?: Int.MAX_VALUE }
        return SetupBoard(isEnrolled = true, open, confirmed, passed, checking)
    }

    /** Moves a [confirmed] check to the finished ones. */
    fun settle(id: SetupCheckId): SetupBoard {
        val check = open.firstOrNull { it.id == id && id in confirmed } ?: return this
        return copy(open = open - check, confirmed = confirmed - id, passed = listOf(check) + passed)
    }

    fun headline(isRevoked: Boolean = false, isRemoteAllowed: Boolean = true): SetupHeadline = when {
        !isEnrolled -> SetupHeadline(
            words = if (isRevoked) "Pair this phone again" else "Pair this phone",
            line = "Computer needs your server for everything",
            needsYou = true,
        )
        open.isNotEmpty() -> SetupHeadline(
            count = open.size,
            words = if (open.size == 1) " thing left" else " things left",
            line = if (open.any { it.id == SetupCheckId.SERVER && it.id !in confirmed }) {
                "Computer cannot be reached from here right now"
            } else {
                "Computer works, but not with everything here"
            },
            needsYou = true,
        )
        checking.isNotEmpty() -> SetupHeadline(words = "Checking…", line = "One moment")
        else -> SetupHeadline(
            words = "All set",
            line = if (isRemoteAllowed) "Computer can use everything it needs" else "Remote phone control is off",
        )
    }
}

/** @property needsYou whether it asks for something, which is what bold means. */
internal data class SetupHeadline(
    val words: String,
    val line: String,
    val count: Int? = null,
    val needsYou: Boolean = false,
)
