package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.ui.reference.mainViews
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem

/** What the prototypes share, so that they look like one app: Reforma for headlines and nothing else. */
internal object LabType {
    /** The title of a screen. */
    val screen: TextStyle
        @OptIn(ExperimentalMaterial3ExpressiveApi::class)
        @Composable get() = MaterialTheme.typography.displaySmallEmphasized
            .copy(fontFamily = Reforma1969FontFamily, fontWeight = FontWeight.Bold)

    /** The one line that a card or an empty screen is about. */
    val headline: TextStyle
        @OptIn(ExperimentalMaterial3ExpressiveApi::class)
        @Composable get() = MaterialTheme.typography.headlineSmallEmphasized
            .copy(fontFamily = Reforma1969FontFamily, fontWeight = FontWeight.Bold)
}

/** The content of the design reference. */
internal object LabData {
    private val feed = checkNotNull(mainViews().getValue("conversations").backend.cachedHistoryFeed.value)
    val active: List<HistoryActiveThread> = feed.activeThreads
    val history: List<HistoryItem> = feed.items
    val thread: LoadedTurns =
        checkNotNull(mainViews().getValue("thread").backend.cachedConversation(THREAD))

    private const val THREAD = 7L
}
