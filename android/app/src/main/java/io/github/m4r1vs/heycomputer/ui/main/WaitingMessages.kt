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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy

/** A follow-up that is asked when the turn that runs is over. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun WaitingMessageItem(
    text: String,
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
                Text(text, style = MaterialTheme.typography.bodyLarge)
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
