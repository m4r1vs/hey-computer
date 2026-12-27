package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.SearchOff
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy

/** What is shown in place of the list. */
internal enum class ListNotice { LOADING, EMPTY, NOTHING_FOUND, FAILED, SEARCH_FAILED }

/** For one who has not asked anything yet. */
@Composable
internal fun NoConversations(modifier: Modifier = Modifier) = Notice(
    icon = Icons.Rounded.Forum,
    title = SharedCopy.shared.empty.conversations,
    text = "Ask something below, or hold the side button.",
    modifier = modifier,
)

/** For a search without a result. If it [isFiltered], the filter may be the reason. */
@Composable
internal fun NothingFound(isFiltered: Boolean, modifier: Modifier = Modifier) = Notice(
    icon = Icons.Rounded.SearchOff,
    title = "No matching conversations",
    text = if (isFiltered) "Turn off the filter to see the others." else "Try a different search term.",
    modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite },
)

@Composable
internal fun LoadingFailed(
    message: String,
    isRevoked: Boolean,
    onRetry: () -> Unit,
    onOpenSetup: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            text = message,
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.error,
            textAlign = TextAlign.Center,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = onRetry) { Text("Retry") }
            if (isRevoked) FilledTonalButton(onClick = onOpenSetup) { Text("Open Setup") }
        }
    }
}

@Composable
private fun Notice(icon: ImageVector, title: String, text: String, modifier: Modifier) {
    Column(
        modifier = modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            modifier = Modifier.size(48.dp),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(text = title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        Text(
            text = text,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
}
