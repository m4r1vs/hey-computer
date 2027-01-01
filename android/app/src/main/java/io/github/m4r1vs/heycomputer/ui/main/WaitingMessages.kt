package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.InputSource

/** Written while Computer works. It is a turn of its own, which starts when the one that runs is over. */
internal data class WaitingMessage(
    /** Of the row, which is there before the server has given a [turnId]. */
    val key: String,
    val turnId: Long?,
    val text: String,
    val source: InputSource = InputSource.TYPED,
)

/** What waits in one conversation, from this phone and all others, the oldest first. */
@Stable
internal class WaitingMessages {
    var all by mutableStateOf(emptyList<WaitingMessage>())
        private set

    /** Goes up with each change that is made here. What the server was asked before that is out of date. */
    var changes = 0
        private set

    fun add(text: String, source: InputSource): WaitingMessage {
        val message = WaitingMessage("waiting_${++changes}", turnId = null, text, source)
        all = all + message
        return message
    }

    fun accepted(message: WaitingMessage, turnId: Long) {
        changes++
        all = all.filter { it.turnId != turnId }.map { if (it.key == message.key) it.copy(turnId = turnId) else it }
    }

    fun remove(message: WaitingMessage) {
        changes++
        all = all.filter { it.key != message.key }
    }

    /** True if one of them waits no longer, so that there is more to read in the conversation. */
    fun see(queued: List<HistoryActiveThread>): Boolean {
        val before = all
        val known = before.associateBy { it.turnId }
        all = queued.map { known[it.id] ?: WaitingMessage("turn_${it.id}", it.id, it.request) } +
            before.filter { it.turnId == null }
        return before.any { own -> own.turnId != null && queued.none { it.id == own.turnId } }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun WaitingMessageItem(
    message: WaitingMessage,
    /** Null while there is nothing that it could interrupt. */
    onNudge: (() -> Unit)?,
    onRemove: () -> Unit,
    enabled: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val words = SharedCopy.shared
    Column(modifier.fillMaxWidth(), horizontalAlignment = Alignment.End) {
        // The bubble that it will be, but not filled yet.
        Surface(
            modifier = Modifier.widthIn(max = 320.dp).semantics(mergeDescendants = true) {},
            shape = PROMPT_SHAPE,
            color = colors.surface,
            contentColor = colors.onSurfaceVariant,
            border = BorderStroke(1.dp, colors.outlineVariant),
        ) {
            Row(
                modifier = Modifier.padding(start = 12.dp, end = 16.dp, top = 10.dp, bottom = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Schedule,
                    contentDescription = words.list.queued,
                    modifier = Modifier.padding(top = 2.dp).size(20.dp),
                )
                Text(message.text, style = MaterialTheme.typography.bodyLarge)
            }
        }
        Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            TextButton(onRemove, shapes = ButtonDefaults.shapes(), enabled = enabled) { Text(words.composer.remove) }
            if (onNudge != null) {
                FilledTonalButton(
                    onClick = onNudge,
                    shapes = ButtonDefaults.shapes(),
                    enabled = enabled,
                    modifier = Modifier.semantics {
                        contentDescription = "${words.composer.nudgeNow}, ${words.composer.nudgeHint}"
                    },
                ) { Text(words.composer.nudgeNow) }
            }
        }
    }
}
