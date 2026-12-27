package io.github.m4r1vs.heycomputer.ui.reference

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.rememberMascotState
import io.github.m4r1vs.heycomputer.ui.components.watchedBy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.main.ConversationsGreeting

/** The empty list of conversations, or a search for [searched] in vain, before the list screen has them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun GreetingReference(searched: String?) {
    var draft by remember { mutableStateOf("") }
    var query by remember { mutableStateOf(searched) }
    var caret by remember { mutableStateOf<Offset?>(null) }
    val mascot = rememberMascotState(sideways = 0.7f)
    Column(
        Modifier
            .fillMaxSize()
            .watchedBy(mascot)
            .windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars)),
    ) {
        TopAppBar(title = { Text(SharedCopy.shared.sections.conversations) })
        ConversationsGreeting(
            draft = draft,
            onSuggest = { draft = it },
            query = query,
            onAskInstead = {
                draft = "$it "
                query = null
            },
            onClearSearch = { query = null },
            mascot = mascot,
            caret = { caret },
            modifier = Modifier.weight(1f).fillMaxWidth(),
        )
        Composer(
            text = draft,
            onTextChange = { draft = it },
            placeholder = SharedCopy.shared.ask.placeholder,
            onSend = {
                draft = ""
                mascot.cheer()
            },
            onDictate = {},
            onCaret = { caret = it },
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
        )
    }
}

/** For [ReferenceActivity], with what is searched for. */
internal val GREETINGS: Map<String, String?> = mapOf(
    "conversations-greeting" to null,
    "conversations-greeting-search" to "boat trip",
)
