package io.github.m4r1vs.heycomputer.markdown

import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.transform

/** Parsing again for every few letters would keep a core busy and look no smoother. */
internal const val PARSE_INTERVAL_MS = 80L

/** A parsed answer. Without a [document] the [source] is shown as it is. */
internal data class ParsedMarkdown(val source: String, val document: MarkdownDocument?)

/**
 * Parses the latest text, then waits for [intervalMs]. Texts that come meanwhile are skipped except
 * for the newest, so the last result always belongs to the last text.
 */
internal fun Flow<String>.parsedAtMostEvery(
    intervalMs: () -> Long,
    parse: suspend (String) -> MarkdownDocument?,
): Flow<ParsedMarkdown> = conflate().transform { source ->
    emit(ParsedMarkdown(source, parse(source)))
    delay(intervalMs())
}

/** The text of [markdown] without markup, or [markdown] itself if [render] has nothing for it. */
fun plainTextOrSource(
    markdown: String,
    render: (String) -> String? = MarkdownNative::textOf,
): String = if (hasNoText(markdown)) "" else render(markdown)?.takeIf { it.isNotBlank() } ?: markdown

private val OPENABLE_SCHEMES = setOf("http", "https", "mailto")

/** An answer can carry any URL. Only these may leave the app, never `intent:` or `file:`. */
internal fun isOpenableUrl(url: String): Boolean =
    url.substringBefore(':', missingDelimiterValue = "").lowercase() in OPENABLE_SCHEMES
