package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.MutableIntState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.text.TextLayoutResult
import io.github.m4r1vs.heycomputer.wire.TurnStatus

/** What typing cannot ask for: a search looks at the words of a conversation, not at its state. */
internal enum class ConversationFilter {
    NEEDS_INPUT,
    RUNNING,
    ;

    val label: String
        get() = when (this) {
            NEEDS_INPUT -> TurnStatus.NEEDS_ATTENTION
            RUNNING -> TurnStatus.RUNNING
        }.label

    /** By what the list shows, not by the feed, which takes a moment to know of an answer. */
    fun finds(conversation: ListedConversation): Boolean = when (this) {
        NEEDS_INPUT -> conversation.phase == ConversationPhase.ASKS
        RUNNING -> conversation.phase == ConversationPhase.RUNS
    }

    companion object {
        /**
         * Those that would find one of [conversations]. A [chosen] one stays when the last thing it found is gone:
         * nobody could switch it off otherwise.
         */
        fun offered(
            conversations: List<ListedConversation>,
            chosen: ConversationFilter?,
        ): List<ConversationFilter> = entries.filter { it == chosen || conversations.any(it::finds) }
    }
}

/**
 * The search of the conversations: whether it is open, and what it asks for.
 *
 * It holds the text itself, because the field on screen edits it in place. A screen reads [query] and
 * [filter], which ask for nothing as soon as the search closes, although the bar still shows its text while it
 * shrinks.
 */
@Stable
internal class ConversationsBarState(
    isSearching: Boolean = false,
    text: String = "",
    filter: ConversationFilter? = null,
) {
    var isSearching by mutableStateOf(isSearching)
        private set

    val query: String get() = if (isSearching) textField.text.toString() else ""

    val filter: ConversationFilter? get() = chosen.takeIf { isSearching }

    /** Whether the list is to show less than everything. */
    val isNarrowed: Boolean get() = query.isNotBlank() || filter != null

    /** How far the bar has grown: 0 is the icon, 1 the open bar. The spring goes a little beyond both. */
    val progress: Float get() = growth.value

    internal val textField = TextFieldState(text)
    internal var chosen by mutableStateOf(filter)
    internal val growth = Animatable(if (isSearching) 1f else 0f)
    internal val focus = FocusRequester()

    /** What the finger was doing when it let go, so that the spring carries on from there. */
    internal var releaseVelocity = 0f

    /** Until the bar is an icon again. */
    internal var wasOpen = isSearching

    /** Set by a search that somebody else opened. The bar is grown at once, and takes the focus when it is there. */
    internal var isRequested by mutableStateOf(false)

    internal var writtenText: (() -> TextLayoutResult?)? = null
    internal var writtenPlace: LayoutCoordinates? = null

    /** Where the writing goes on, in the root. It is worked out only for one who asks. */
    fun caret(): Offset? {
        val place = writtenPlace?.takeIf { isSearching && it.isAttached } ?: return null
        // For a moment the text can be longer than the one that is laid out.
        val text = writtenText?.invoke() ?: return null
        val at = text.getCursorRect(textField.selection.end.coerceAtMost(text.layoutInput.text.length)).center
        return place.localToRoot(Offset(at.x.coerceIn(0f, place.size.width.toFloat()), at.y))
    }

    fun open() {
        if (isSearching) return
        reset()
        releaseVelocity = 0f
        wasOpen = true
        isSearching = true
    }

    /** For one who has already asked for the search elsewhere, and is not to wait for the bar to grow. */
    fun openGrown() {
        open()
        isRequested = true
    }

    fun close() = close(velocity = 0f)

    internal fun close(velocity: Float) {
        releaseVelocity = velocity
        isRequested = false
        isSearching = false
    }

    /** To ask for something else. */
    fun clear() = reset()

    /** What was asked for is forgotten when the bar is an icon again. */
    internal fun reset() {
        textField.clearText()
        chosen = null
    }

    companion object {
        val Saver: Saver<ConversationsBarState, Any> = listSaver(
            save = { listOf(it.isSearching, it.query, it.filter?.name) },
            restore = { (isSearching, text, filter) ->
                ConversationsBarState(
                    isSearching = isSearching as Boolean,
                    text = text as String,
                    filter = (filter as String?)?.let(ConversationFilter::valueOf),
                )
            },
        )
    }
}

/**
 * Each new [searchRequestToken] opens the search with the keyboard, at the latest when it [canSearch]. A search
 * that is not possible any more closes.
 */
@Composable
internal fun rememberConversationsBarState(
    searchRequestToken: Int,
    canSearch: Boolean,
    /** The last token that was heard. It is kept outside: the search is another one for each server. */
    answered: MutableIntState,
): ConversationsBarState {
    val startsOpen = searchRequestToken > answered.intValue && canSearch
    val state = rememberSaveable(saver = ConversationsBarState.Saver) {
        ConversationsBarState(isSearching = startsOpen).apply { isRequested = startsOpen }
    }
    LaunchedEffect(searchRequestToken, canSearch) {
        if (!canSearch) {
            state.close()
        } else if (searchRequestToken > answered.intValue) {
            answered.intValue = searchRequestToken
            // One that began open is already on its way.
            if (!state.isRequested) state.openGrown()
        }
    }
    return state
}
