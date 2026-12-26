package io.github.m4r1vs.heycomputer.wear.text

/**
 * Decides whether a Computer answer contains Markdown that cannot be cleanly rendered on a
 * round Wear OS display, in which case the watch shows a prominent "Open on Phone" button.
 *
 * Simple inline emphasis (`**bold**`, `*italic*`) is allowed on the watch and stripped to plain
 * text by [prepareWatchPlainText], whereas structural Markdown (headings, lists, tables, code,
 * links, blockquotes, math, widgets, HTML details) triggers phone handoff.
 */
object MarkdownDetector {
    private val WIDGET_SLOT_REGEX = Regex("""::widget\[[^\]]+]""")
    private val MARKDOWN_LINK_REGEX = Regex("""!?\[[^\]\n]+]\([^)\s\n]+[^)\n]*\)""")
    private val INLINE_CODE_REGEX = Regex("""`[^`\n]+`""")
    private val ORDERED_LIST_REGEX = Regex("""^\d+[.)]\s+\S""")
    private val UNORDERED_LIST_REGEX = Regex("""^[-*+]\s+\S""")
    private val HORIZONTAL_RULE_REGEX = Regex("""^([-*_])(\s*\1){2,}$""")
    private val SIMPLE_BOLD_STAR = Regex("""\*\*([^*\n]+?)\*\*""")
    private val SIMPLE_BOLD_UNDER = Regex("""(?<!\w)__([^_\n]+?)__(?!\w)""")
    private val SIMPLE_ITALIC_STAR = Regex("""(?<!\*)\*([^*\n]+?)\*(?!\*)""")
    private val SIMPLE_ITALIC_UNDER = Regex("""(?<!\w)_([^_\n]+?)_(?!\w)""")
    private val MULTI_BLANK_LINES = Regex("""\n{3,}""")

    fun requiresPhoneHandoff(text: String): Boolean {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return false

        if (WIDGET_SLOT_REGEX.containsMatchIn(trimmed)) return true
        if (trimmed.contains("$$") || trimmed.contains("\\[") || trimmed.contains("\\(")) return true
        if (hasLatexInlineMath(trimmed)) return true
        if (INLINE_CODE_REGEX.containsMatchIn(trimmed)) return true
        if (MARKDOWN_LINK_REGEX.containsMatchIn(trimmed)) return true

        for (rawLine in trimmed.lineSequence()) {
            val indent = rawLine.takeWhile { it == ' ' }.length
            val line = rawLine.trim()
            if (line.isEmpty()) continue
            if (indent <= 3) {
                val hashes = line.takeWhile { it == '#' }.length
                if (hashes in 1..6 && line.length > hashes && (line[hashes] == ' ' || line[hashes] == '\t')) {
                    return true
                }
                if (line.startsWith("```") || line.startsWith("~~~")) return true
                if (line.startsWith('|') && line.count { it == '|' } >= 2) return true
                if (line.startsWith("<details>") || line.startsWith("<details open>")) return true
                if (line.startsWith("> ") || line == ">") return true
                if (HORIZONTAL_RULE_REGEX.matches(line)) return true
            }
            if (UNORDERED_LIST_REGEX.containsMatchIn(line) || ORDERED_LIST_REGEX.containsMatchIn(line)) {
                return true
            }
        }
        return false
    }

    /** Strips simple `**bold**` / `*italic*` wrappers so short prose reads cleanly on the watch. */
    fun prepareWatchPlainText(text: String): String {
        var result = text.trim()
        result = SIMPLE_BOLD_STAR.replace(result, "$1")
        result = SIMPLE_BOLD_UNDER.replace(result, "$1")
        result = SIMPLE_ITALIC_STAR.replace(result, "$1")
        result = SIMPLE_ITALIC_UNDER.replace(result, "$1")
        result = MULTI_BLANK_LINES.replace(result, "\n\n")
        return result.trim()
    }

    /**
     * Inline `$…$` containing LaTeX syntax (`\`, `^`, `_`), matching `src/present.rs::has_latex_inline_math`
     * so currency like "$5 and $10" does not trigger a false positive.
     */
    private fun hasLatexInlineMath(text: String): Boolean {
        var i = 0
        val n = text.length
        while (i < n) {
            when (text[i]) {
                '\\' -> i += 2
                '$' -> {
                    if (i + 1 < n && text[i + 1] == '$') {
                        i += 2
                        continue
                    }
                    if (i + 1 >= n || text[i + 1].isWhitespace()) {
                        i++
                        continue
                    }
                    val start = i + 1
                    var j = start
                    var foundClose = -1
                    while (j < n) {
                        if (text[j] == '\\') {
                            j += 2
                            continue
                        }
                        if (text[j] == '\n') break
                        if (text[j] == '$') {
                            val prevOk = j > start && !text[j - 1].isWhitespace()
                            val nextChar = text.getOrNull(j + 1)
                            val nextOk = nextChar == null || (!nextChar.isLetterOrDigit() && nextChar != '{' && nextChar != '\\')
                            if (prevOk && nextOk) {
                                foundClose = j
                                break
                            }
                        }
                        j++
                    }
                    if (foundClose > start) {
                        val inner = text.substring(start, foundClose)
                        val hasLatexToken = inner.any { it == '\\' || it == '^' || it == '_' }
                        val looksLikeCurrencyOrShell =
                            inner.all { it.isDigit() || it == '_' || it == ',' || it == '.' || it == '-' || it == ' ' }
                        if (hasLatexToken && !looksLikeCurrencyOrShell) {
                            return true
                        }
                        i = foundClose + 1
                    } else {
                        i++
                    }
                }
                else -> i++
            }
        }
        return false
    }
}
