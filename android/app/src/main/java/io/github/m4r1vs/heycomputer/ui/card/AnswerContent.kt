package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LifecycleStartEffect
import io.github.m4r1vs.heycomputer.markdown.AnswerMarkdown
import io.github.m4r1vs.heycomputer.markdown.openLink
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardAbilities
import io.github.m4r1vs.heycomputer.widget.CardAction
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.StoredPhoto
import io.github.m4r1vs.heycomputer.widget.composed
import io.github.m4r1vs.heycomputer.widget.startsTurn
import io.github.m4r1vs.heycomputer.wire.WidgetSpec

/** What the place that shows an answer does for its cards. */
@Immutable
internal data class CardHost(
    val inputs: CardInputs,
    /** Whether a message cannot be sent now. */
    val isAnswering: Boolean,
    val conversationId: Long?,
    /** Null where the daemon cannot be asked to act. */
    val actions: CardActions?,
    /** Null where it cannot be asked for one. */
    val photos: CardPhotos.Opening? = null,
    /** The card that has started the turn that runs now. What it shows is what is carried out. */
    val startedBy: CardKey? = null,
    /** Cards of which the conversation has a newer one. */
    val replaced: Set<CardKey> = emptySet(),
    /** Sends a message. */
    val onPrompt: (String) -> Unit,
    /** Puts a text into the composer, with a placeholder for it. */
    val onCompose: (text: String, hint: String?) -> Unit,
    /** The daemon is asked for something that starts a turn. */
    val onStart: () -> Unit,
)

/** The photos of the conversation called [id], until it is left. */
@Composable
internal fun rememberPhotos(photos: CardPhotos?, id: Any?): CardPhotos.Opening? {
    val opening = remember(photos, id) { photos?.open() }
    DisposableEffect(opening) { onDispose { opening?.close() } }
    return opening
}

/** The same for the overlay, which stays what it is while it is hidden. What it loads then would be loaded twice. */
@Composable
internal fun rememberPhotosWhileShown(photos: CardPhotos?, id: Any?): CardPhotos.Opening? {
    var times by remember { mutableIntStateOf(0) }
    val opening = rememberPhotos(photos, id to times)
    LifecycleStartEffect(opening) {
        if (opening?.isClosed == true) times++
        onStopOrDispose { opening?.close() }
    }
    return opening
}

/** An answer: its text, with its cards where Computer put them. */
@Composable
internal fun AnswerContent(
    turnId: Long?,
    markdown: String,
    widgets: List<WidgetSpec>,
    streaming: Boolean,
    host: CardHost,
    modifier: Modifier = Modifier,
    selectable: Boolean = false,
    onLinkClick: ((String) -> Unit)? = null,
    onTextClick: (() -> Unit)? = null,
    /** Of the rows of a card. */
    container: Color = MaterialTheme.colorScheme.surfaceContainer,
) {
    val context = LocalContext.current
    val names = remember(widgets) { widgets.map { (it.slot ?: it.id) to it.kind } }
    val cards = remember(widgets) { widgets.map { Card.of(it.view) } }
    AnswerMarkdown(markdown, streaming, names, modifier, selectable, onLinkClick, onTextClick) { index ->
        val widget = widgets[index]
        val card = cards[index]
        // Accepted before anything else comes, so a card always has a turn.
        val key = CardKey(turnId ?: 0L, widget.id)
        if (card == null) {
            Text(
                "${widget.title}: this card cannot be shown here.",
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium,
            )
            return@AnswerMarkdown
        }
        CardContent(
            key = key,
            card = card,
            inputs = host.inputs,
            onAction = { control, action, before ->
                when (action) {
                    is CardAction.Url -> if (onLinkClick != null) onLinkClick(action.url) else openLink(context, action.url)
                    is CardAction.Prompt -> host.onPrompt(action.text)
                    is CardAction.Compose -> {
                        val values = host.inputs.values(key, card)
                        host.onCompose(card.composed(action.text, values, SharedCopy.shared.card.changes), action.hint)
                    }
                    is CardAction.Submit, is CardAction.Host -> {
                        if (action.startsTurn) host.onStart()
                        host.actions?.run(key, host.conversationId, widget, card, control, before)
                    }
                    CardAction.Unknown -> Unit
                }
            },
            isReplaced = key in host.replaced,
            abilities = CardAbilities(
                isAnswering = host.isAnswering || host.actions?.isStarting == true,
                hasDaemonActions = host.actions != null && widget.rev != null,
            ),
            container = container,
            isPending = { control ->
                val isHeld = host.startedBy == key || host.actions?.isHeld(key) == true
                isHeld && control !is CardNode.Button || control.name?.let { host.actions?.isPending(key, it) } == true
            },
            notice = host.actions?.notice(key),
            photo = if (turnId == null) null else widget.rev?.let { rev -> host.photos?.let { StoredPhoto(it, key, rev) } },
        )
    }
}
