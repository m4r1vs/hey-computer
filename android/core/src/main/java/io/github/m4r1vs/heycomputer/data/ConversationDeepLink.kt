package io.github.m4r1vs.heycomputer.data

import java.net.URI
import java.net.URISyntaxException

sealed interface ConversationDeepLink {
    data class Conversation(val conversationId: Long) : ConversationDeepLink
    data object Conversations : ConversationDeepLink
    data object PairWatch : ConversationDeepLink

    companion object {
        const val SCHEME = "heycomputer"
        const val HOST_CONVERSATION = "conversation"
        const val HOST_CONVERSATIONS = "conversations"
        const val HOST_PAIR_WATCH = "pair-watch"

        fun conversationUri(conversationId: Long): String =
            "$SCHEME://$HOST_CONVERSATION/$conversationId"

        fun conversationsUri(): String = "$SCHEME://$HOST_CONVERSATIONS"

        fun pairWatchUri(): String = "$SCHEME://$HOST_PAIR_WATCH"

        fun parse(raw: String?): ConversationDeepLink? {
            if (raw.isNullOrBlank()) return null
            val uri = try {
                URI(raw)
            } catch (_: URISyntaxException) {
                return null
            }
            if (!uri.scheme.equals(SCHEME, ignoreCase = true)) return null
            if (uri.rawUserInfo != null || uri.port != -1) return null
            return when (uri.host?.lowercase()) {
                HOST_CONVERSATIONS -> {
                    val path = uri.rawPath.orEmpty().trim('/')
                    if (path.isEmpty()) Conversations else null
                }

                HOST_PAIR_WATCH -> {
                    val path = uri.rawPath.orEmpty().trim('/')
                    if (path.isEmpty()) PairWatch else null
                }

                HOST_CONVERSATION -> {
                    val segment = uri.rawPath.orEmpty().trim('/')
                    if (segment.isEmpty() || '/' in segment) return null
                    val id = segment.toLongOrNull() ?: return null
                    if (id >= 0L) Conversation(id) else null
                }

                else -> null
            }
        }
    }
}
