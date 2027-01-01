package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.FilterListOff
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.SearchOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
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
internal enum class ListNotice {
    LOADING,
    FAILED,
    SEARCH_FAILED,

    /** There are no conversations. */
    EMPTY,

    /** None that the search asks for, neither here nor on the server. */
    NOTHING_FOUND,

    /** There would be some without the filter. */
    FILTERED_OUT,
}

/**
 * What to say in place of the list, if anything, for the number of [all] conversations, of those [matching] the
 * search and of those [shown] with the filter. [last] is what was said until now.
 */
internal fun listNotice(
    all: Int,
    matching: Int,
    shown: Int,
    isSearch: Boolean,
    isSearching: Boolean,
    hasLoaded: Boolean,
    hasFailed: Boolean,
    last: ListNotice?,
): ListNotice? = when {
    shown > 0 -> null
    isSearch && hasFailed -> ListNotice.SEARCH_FAILED
    // The edge of the bar says that there may be more. Nobody goes and comes back for each letter.
    isSearching -> last?.takeIf { it == ListNotice.NOTHING_FOUND }
    // A search has its own answer. The list is not even read while there is one.
    !hasLoaded && !isSearch -> ListNotice.LOADING
    all == 0 && !isSearch -> if (hasFailed) ListNotice.FAILED else ListNotice.EMPTY
    matching > 0 -> ListNotice.FILTERED_OUT
    else -> ListNotice.NOTHING_FOUND
}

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

/** By [filter] alone, or together with what is searched for if that is null. */
@Composable
internal fun FilteredOut(filter: ConversationFilter?, modifier: Modifier = Modifier) = Notice(
    icon = Icons.Rounded.FilterListOff,
    title = when (filter) {
        ConversationFilter.NEEDS_INPUT -> "Nothing needs your input"
        ConversationFilter.RUNNING -> "Nothing is running"
        null -> SharedCopy.shared.list.noMatches
    },
    hint = "Turn off the filter to see the others.",
    modifier = modifier,
)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun NothingFound(onClear: () -> Unit, modifier: Modifier = Modifier) = with(SharedCopy.shared.list) {
    Notice(Icons.Rounded.SearchOff, noMatches, noMatchesHint, modifier) {
        FilledTonalButton(onClick = onClear, shapes = ButtonDefaults.shapes(), modifier = Modifier.padding(top = 4.dp)) {
            Text(clearSearch)
        }
    }
}

/** A conversation does not start here, so that it says where one does. */
@Composable
internal fun NothingYet(modifier: Modifier = Modifier) = Notice(
    icon = Icons.Rounded.Forum,
    title = SharedCopy.shared.empty.conversations,
    hint = "Hold the side button to ask ${SharedCopy.shared.brand.ai}.",
    modifier = modifier,
)

@Composable
private fun Notice(
    icon: ImageVector,
    title: String,
    hint: String,
    modifier: Modifier = Modifier,
    action: @Composable () -> Unit = {},
) {
    Column(
        modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(icon, contentDescription = null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(title, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        Text(
            text = hint,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        action()
    }
}
