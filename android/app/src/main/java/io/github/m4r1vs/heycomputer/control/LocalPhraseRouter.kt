package io.github.m4r1vs.heycomputer.control

import java.util.Locale
import kotlin.math.roundToInt

sealed interface LocalAction {
    data class SetTimer(
        val lengthSeconds: Int,
        val displayDuration: String,
        val confirmationHeadline: String,
    ) : LocalAction
}

interface LocalPhraseMatcher {
    fun match(normalized: String, original: String): LocalAction?
}

class LocalPhraseRouter(
    private val matchers: List<LocalPhraseMatcher> = listOf(SetTimerMatcher),
) {
    fun match(rawText: String): LocalAction? {
        val original = rawText.trim()
        if (original.isEmpty()) return null
        val normalized = normalize(original)
        if (normalized.isEmpty()) return null
        for (matcher in matchers) {
            val action = matcher.match(normalized, original)
            if (action != null) return action
        }
        return null
    }

    companion object {
        private val TRAILING_PUNCTUATION = Regex("""[.!?]+$""")
        private val INNER_HYPHENS = Regex("""(?<=\p{L}|\p{N})[-–—]+(?=\p{L}|\p{N})""")
        private val MULTI_WHITESPACE = Regex("""\s+""")

        internal fun normalize(rawText: String): String =
            rawText
                .trim()
                .lowercase(Locale.ROOT)
                .replace(TRAILING_PUNCTUATION, "")
                .trim()
                .replace(INNER_HYPHENS, " ")
                .replace(MULTI_WHITESPACE, " ")
                .trim()
    }
}

object SetTimerMatcher : LocalPhraseMatcher {
    private const val MIN_TIMER_SECONDS = 1
    private const val MAX_TIMER_SECONDS = 86_400

    private val EN_PATTERN = Regex(
        """^(?:please\s+)?set\s+(?:a|an)\s+(.+?)\s+(?:minute|minutes|min|mins)\s+timer$""",
    )
    private val EN_SINGLE_MINUTE_PATTERN = Regex(
        """^(?:please\s+)?set\s+(?:a|an)\s+(?:minute|min)\s+timer$""",
    )
    private val DE_PATTERN = Regex(
        """^(?:bitte\s+)?(?:(?:stell|stelle|setz|setze)\s+(?:(?:einen|eine|ein)\s+)?)?(.+?)\s+(?:minute|minuten|min)\s+timer$""",
    )
    private val DE_SINGLE_MINUTE_PATTERN = Regex(
        """^(?:bitte\s+)?(?:(?:stell|stelle|setz|setze)\s+)?(?:einen|eine|ein)\s+(?:minute|min)\s+timer$""",
    )

    private val DECIMAL_NUMBER = Regex("""^\d+(?:\.\d+)?$""")
    private val DE_COMPOUND = Regex("""^([a-zäöüß]+)\s*und\s*([a-zäöüß]+)$""")

    private val EN_UNITS = mapOf(
        "a" to 1,
        "an" to 1,
        "one" to 1,
        "two" to 2,
        "three" to 3,
        "four" to 4,
        "five" to 5,
        "six" to 6,
        "seven" to 7,
        "eight" to 8,
        "nine" to 9,
    )

    private val EN_TEENS = mapOf(
        "ten" to 10,
        "eleven" to 11,
        "twelve" to 12,
        "thirteen" to 13,
        "fourteen" to 14,
        "fifteen" to 15,
        "sixteen" to 16,
        "seventeen" to 17,
        "eighteen" to 18,
        "nineteen" to 19,
    )

    private val EN_TENS = mapOf(
        "twenty" to 20,
        "thirty" to 30,
        "forty" to 40,
        "fifty" to 50,
        "sixty" to 60,
        "seventy" to 70,
        "eighty" to 80,
        "ninety" to 90,
    )

    private val DE_UNITS = mapOf(
        "ein" to 1,
        "eine" to 1,
        "einen" to 1,
        "eins" to 1,
        "zwei" to 2,
        "zwo" to 2,
        "drei" to 3,
        "vier" to 4,
        "fünf" to 5,
        "fuenf" to 5,
        "sechs" to 6,
        "sieben" to 7,
        "acht" to 8,
        "neun" to 9,
    )

    private val DE_TEENS = mapOf(
        "zehn" to 10,
        "elf" to 11,
        "zwölf" to 12,
        "zwoelf" to 12,
        "dreizehn" to 13,
        "vierzehn" to 14,
        "fünfzehn" to 15,
        "fuenfzehn" to 15,
        "sechzehn" to 16,
        "siebzehn" to 17,
        "achtzehn" to 18,
        "neunzehn" to 19,
    )

    private val DE_TENS = mapOf(
        "zwanzig" to 20,
        "dreißig" to 30,
        "dreissig" to 30,
        "vierzig" to 40,
        "fünfzig" to 50,
        "fuenfzig" to 50,
        "sechzig" to 60,
        "siebzig" to 70,
        "achtzig" to 80,
        "neunzig" to 90,
    )

    override fun match(normalized: String, original: String): LocalAction? {
        if (EN_SINGLE_MINUTE_PATTERN.matches(normalized)) {
            return buildTimerAction(lengthSeconds = 60, isGerman = false)
        }
        EN_PATTERN.matchEntire(normalized)?.let { result ->
            val minutes = parseMinutes(result.groupValues[1], isGerman = false) ?: return null
            return toTimerAction(minutes, isGerman = false)
        }

        if (DE_SINGLE_MINUTE_PATTERN.matches(normalized)) {
            return buildTimerAction(lengthSeconds = 60, isGerman = true)
        }
        DE_PATTERN.matchEntire(normalized)?.let { result ->
            val minutes = parseMinutes(result.groupValues[1], isGerman = true) ?: return null
            return toTimerAction(minutes, isGerman = true)
        }

        return null
    }

    private fun parseMinutes(rawToken: String, isGerman: Boolean): Double? {
        val token = rawToken.trim().replace(',', '.')
        if (token.isEmpty()) return null

        if (DECIMAL_NUMBER.matches(token)) {
            return token.toDoubleOrNull()?.takeIf { it.isFinite() }
        }

        val intValue = if (isGerman) {
            parseGermanNumberWord(token)
        } else {
            parseEnglishNumberWord(token)
        }
        return intValue?.toDouble()
    }

    private fun parseEnglishNumberWord(token: String): Int? {
        EN_UNITS[token]?.let { return it }
        EN_TEENS[token]?.let { return it }
        EN_TENS[token]?.let { return it }

        val parts = token.split(' ').filter { it.isNotEmpty() }
        if (parts.size == 2) {
            val tens = EN_TENS[parts[0]] ?: return null
            val unit = EN_UNITS[parts[1]] ?: return null
            if (parts[1] == "a" || parts[1] == "an") return null
            return tens + unit
        }
        return null
    }

    private fun parseGermanNumberWord(token: String): Int? {
        DE_UNITS[token]?.let { return it }
        DE_TEENS[token]?.let { return it }
        DE_TENS[token]?.let { return it }

        DE_COMPOUND.matchEntire(token)?.let { match ->
            val unitWord = match.groupValues[1]
            val tensWord = match.groupValues[2]
            val unit = DE_UNITS[unitWord] ?: return null
            val tens = DE_TENS[tensWord] ?: return null
            return tens + unit
        }
        return null
    }

    private fun toTimerAction(minutes: Double, isGerman: Boolean): LocalAction.SetTimer? {
        if (!minutes.isFinite() || minutes <= 0.0) return null
        val rawSeconds = minutes * 60.0
        if (!rawSeconds.isFinite() || rawSeconds < MIN_TIMER_SECONDS.toDouble() || rawSeconds > MAX_TIMER_SECONDS.toDouble()) {
            return null
        }
        val lengthSeconds = rawSeconds.roundToInt()
        if (lengthSeconds !in MIN_TIMER_SECONDS..MAX_TIMER_SECONDS) return null
        return buildTimerAction(lengthSeconds, isGerman)
    }

    private fun buildTimerAction(lengthSeconds: Int, isGerman: Boolean): LocalAction.SetTimer {
        if (lengthSeconds % 60 == 0) {
            val wholeMinutes = lengthSeconds / 60
            return if (isGerman) {
                val display = if (wholeMinutes == 1) "1 Minute" else "$wholeMinutes Minuten"
                val headline = if (wholeMinutes == 1) {
                    "1-Minute-Timer gestellt"
                } else {
                    "$wholeMinutes-Minuten-Timer gestellt"
                }
                LocalAction.SetTimer(lengthSeconds, display, headline)
            } else {
                val display = if (wholeMinutes == 1) "1 minute" else "$wholeMinutes minutes"
                val headline = "$wholeMinutes-minute timer set"
                LocalAction.SetTimer(lengthSeconds, display, headline)
            }
        }

        val mins = lengthSeconds / 60
        val secs = lengthSeconds % 60
        val compact = if (mins > 0) "${mins}m ${secs}s" else "${secs}s"
        val headline = if (isGerman) {
            "Timer für $compact gestellt"
        } else {
            "$compact timer set"
        }
        return LocalAction.SetTimer(lengthSeconds, compact, headline)
    }
}
