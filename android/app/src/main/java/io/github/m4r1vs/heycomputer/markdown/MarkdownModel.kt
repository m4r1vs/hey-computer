package io.github.m4r1vs.heycomputer.markdown

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/*
 * The tree `crates/hc-markdown` makes from an answer, as it arrives in JSON.
 *
 * All classes are immutable with value equality, and say so to Compose: while an answer streams,
 * every parse makes a new tree, and a block that did not change must not be laid out again.
 */

private val TreeJson = Json { ignoreUnknownKeys = true }

@Immutable
@Serializable
data class MarkdownDocument(val blocks: List<Block>) {
    companion object {
        fun decode(json: String): MarkdownDocument = TreeJson.decodeFromString(json)
    }
}

@Immutable
@Serializable
sealed interface Block {
    @Immutable
    @Serializable
    @SerialName("heading")
    data class Heading(val level: Int, val content: List<Inline>) : Block

    @Immutable
    @Serializable
    @SerialName("paragraph")
    data class Paragraph(val content: List<Inline>) : Block

    @Immutable
    @Serializable
    @SerialName("rule")
    data object Rule : Block

    /** Ordered if it has a [start]. */
    @Immutable
    @Serializable
    @SerialName("list")
    data class BulletOrNumberList(
        val start: Int? = null,
        val tight: Boolean,
        val items: List<ListItem>,
    ) : Block

    @Immutable
    @Serializable
    @SerialName("quote")
    data class Quote(val blocks: List<Block>) : Block

    @Immutable
    @Serializable
    @SerialName("callout")
    data class Callout(val kind: CalloutKind, val title: String, val blocks: List<Block>) : Block

    /** Folded away until someone opens it, unless it is [open] from the start. */
    @Immutable
    @Serializable
    @SerialName("details")
    data class Details(val open: Boolean, val summary: List<Inline>, val blocks: List<Block>) : Block

    @Immutable
    @Serializable
    @SerialName("code")
    data class Code(
        val lang: String,
        val raw: String,
        val lines: List<List<CodeRun>>,
    ) : Block

    @Immutable
    @Serializable
    @SerialName("table")
    data class Table(
        val alignments: List<ColumnAlignment>,
        val header: List<List<Inline>>,
        val rows: List<List<List<Inline>>>,
    ) : Block

    @Immutable
    @Serializable
    @SerialName("math")
    data class Math(val tex: String) : Block

    @Immutable
    @Serializable
    @SerialName("footnote")
    data class Footnote(val label: String, val number: Int, val blocks: List<Block>) : Block
}

@Immutable
@Serializable
sealed interface Inline {
    @Immutable
    @Serializable
    @SerialName("text")
    data class Text(val text: String) : Inline

    @Immutable
    @Serializable
    @SerialName("code")
    data class Code(val text: String) : Inline

    @Immutable
    @Serializable
    @SerialName("math")
    data class Math(val tex: String) : Inline

    /** `$$` within a paragraph. */
    @Immutable
    @Serializable
    @SerialName("display_math")
    data class DisplayMath(val tex: String) : Inline

    @Immutable
    @Serializable
    @SerialName("soft_break")
    data object SoftBreak : Inline

    @Immutable
    @Serializable
    @SerialName("hard_break")
    data object HardBreak : Inline

    @Immutable
    @Serializable
    @SerialName("strong")
    data class Strong(val content: List<Inline>) : Inline

    @Immutable
    @Serializable
    @SerialName("emphasis")
    data class Emphasis(val content: List<Inline>) : Inline

    @Immutable
    @Serializable
    @SerialName("strike")
    data class Strike(val content: List<Inline>) : Inline

    @Immutable
    @Serializable
    @SerialName("link")
    data class Link(val url: String, val content: List<Inline>) : Inline

    /** The [url] is an https address, or null for an image that is not loaded from elsewhere. */
    @Immutable
    @Serializable
    @SerialName("image")
    data class Image(val url: String?, val alt: String) : Inline

    @Immutable
    @Serializable
    @SerialName("footnote_ref")
    data class FootnoteRef(val label: String, val number: Int) : Inline
}

@Immutable
@Serializable
data class ListItem(val checked: Boolean? = null, val blocks: List<Block>)

@Immutable
@Serializable
data class CodeRun(val token: CodeToken, val text: String)

@Serializable
enum class CodeToken {
    @SerialName("fg") FOREGROUND,
    @SerialName("comment") COMMENT,
    @SerialName("doc") DOC,
    @SerialName("kw") KEYWORD,
    @SerialName("op") OPERATOR,
    @SerialName("str") STRING,
    @SerialName("fn") FUNCTION,
    @SerialName("entity") ENTITY,
    @SerialName("type") TYPE,
    @SerialName("prop") PROPERTY,
    @SerialName("num") NUMBER,
    @SerialName("meta") META,
}

@Serializable
enum class CalloutKind {
    @SerialName("note") NOTE,
    @SerialName("tip") TIP,
    @SerialName("important") IMPORTANT,
    @SerialName("warning") WARNING,
    @SerialName("caution") CAUTION,
}

@Serializable
enum class ColumnAlignment {
    @SerialName("none") NONE,
    @SerialName("left") LEFT,
    @SerialName("center") CENTER,
    @SerialName("right") RIGHT,
}

/**
 * A formula as positioned glyphs of `Euler-Math.otf`. In em, y down, with the origin at the start
 * of the baseline.
 */
@Immutable
@Serializable
data class MathLayout(
    val width: Float,
    val ascent: Float,
    val descent: Float,
    val items: List<MathItem>,
) {
    companion object {
        fun decode(json: String): MathLayout = TreeJson.decodeFromString(json)
    }
}

@Immutable
@Serializable
sealed interface MathItem {
    val x: Float
    val y: Float

    @Immutable
    @Serializable
    @SerialName("glyph")
    data class Glyph(
        val id: Int,
        override val x: Float,
        override val y: Float,
        val size: Float,
    ) : MathItem

    @Immutable
    @Serializable
    @SerialName("rule")
    data class Rule(
        override val x: Float,
        override val y: Float,
        val width: Float,
        val height: Float,
    ) : MathItem
}
