package io.github.m4r1vs.heycomputer.markdown

/** One line of code whose tabs are spaces up to the next stop, since a text of Compose draws a tab as wide as one space. */
internal class TabStops(private val width: Int = 4) {
    private var column = 0

    /** [text] stands behind what was given before. */
    fun expand(text: String): String {
        if ('\t' !in text) {
            column += text.length
            return text
        }
        return buildString {
            for (char in text) {
                val count = if (char == '\t') width - column % width else 1
                if (char == '\t') append(" ".repeat(count)) else append(char)
                column += count
            }
        }
    }
}
