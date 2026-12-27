package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import java.util.Locale

private val WHITESPACE = Regex("\\s+")

/** The words of [query], each of which has to be found. */
internal fun queryTokens(query: String): List<String> {
    val trimmed = query.trim()
    if (trimmed.isEmpty()) return emptyList()
    return trimmed.lowercase(Locale.ROOT).split(WHITESPACE).filter { it.isNotEmpty() }
}

private fun matchesAllTokens(tokens: List<String>, fields: List<String?>): Boolean {
    if (tokens.isEmpty()) return true
    val searchable = fields.mapNotNull { it?.takeIf(String::isNotEmpty)?.lowercase(Locale.ROOT) }
    return tokens.all { token -> searchable.any { field -> field.contains(token) } }
}

internal fun activeThreadMatchesQuery(thread: HistoryActiveThread, query: String): Boolean =
    activeThreadMatchesTokens(thread, queryTokens(query))

internal fun historyItemMatchesQuery(item: HistoryItem, query: String): Boolean =
    historyItemMatchesTokens(item, queryTokens(query))

internal fun filterActiveThreads(
    threads: List<HistoryActiveThread>,
    query: String,
): List<HistoryActiveThread> {
    val tokens = queryTokens(query)
    if (tokens.isEmpty()) return threads
    return threads.filter { activeThreadMatchesTokens(it, tokens) }
}

internal fun filterHistoryItems(
    items: List<HistoryItem>,
    query: String,
): List<HistoryItem> {
    val tokens = queryTokens(query)
    if (tokens.isEmpty()) return items
    return items.filter { historyItemMatchesTokens(it, tokens) }
}

private fun activeThreadMatchesTokens(thread: HistoryActiveThread, tokens: List<String>): Boolean =
    matchesAllTokens(
        tokens,
        listOf(
            thread.title,
            thread.request,
            thread.latestStatus,
            thread.pendingQuestion?.question,
            thread.scheduleName,
            thread.projectSlug,
        ),
    )

private fun historyItemMatchesTokens(item: HistoryItem, tokens: List<String>): Boolean =
    matchesAllTokens(
        tokens,
        listOf(
            item.title,
            item.requestPreview,
            item.answerPreview,
            item.errorPreview,
            item.scheduleName,
            item.projectSlug,
        ),
    )
