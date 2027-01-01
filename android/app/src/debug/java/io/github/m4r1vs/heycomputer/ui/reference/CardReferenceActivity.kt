package io.github.m4r1vs.heycomputer.ui.reference

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.card.CardContent
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.rememberMascotState
import io.github.m4r1vs.heycomputer.ui.composer.BarWave
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.composer.composerChanges
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardAbilities
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.StoredPhoto

/**
 * Cards of `tests/fixtures/widgets`, as they stand in an answer. `view` names them without `.json`, separated by `,`.
 *
 * - `replaced`: a newer card has taken their place.
 * - `answering`: an answer is on its way, so nothing can be sent.
 * - `actions`: false is an app that cannot ask the daemon to act.
 * - `ticks`: so many ticks are changed at first, and the input bar below the cards tells about them.
 *
 *     adb shell am start -S -n io.github.m4r1vs.heycomputer/.ui.reference.CardReferenceActivity --es view hue_rooms
 */
class CardReferenceActivity : ComponentActivity() {
    private val inputs = CardInputs()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val widgets = intent.getStringExtra("view").orEmpty().split(',')
            .mapIndexed { index, name -> fixture(assets, name).copy(id = "$index") }
        val cards = widgets.map { checkNotNull(Card.of(it.view)) }
        val isReplaced = intent.getBooleanExtra("replaced", false)
        val abilities = CardAbilities(
            isAnswering = intent.getBooleanExtra("answering", false),
            hasDaemonActions = intent.getBooleanExtra("actions", true),
        )
        val ticks = intent.getIntExtra("ticks", 0)
        val photos = referencePhotos(intent).open()
        cards.forEachIndexed { index, card -> inputs.tick(CardKey(1, "$index"), card, ticks) }
        setContent {
            HeyComputerTheme {
                Surface(Modifier.fillMaxSize()) {
                    Column(Modifier.safeDrawingPadding().imePadding()) {
                        Column(
                            Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),
                            Arrangement.spacedBy(40.dp),
                        ) {
                            cards.forEachIndexed { index, card ->
                                CardContent(
                                    key = CardKey(1, "$index"),
                                    card = card,
                                    inputs = inputs,
                                    onAction = { _, _, _ -> },
                                    isReplaced = isReplaced,
                                    abilities = abilities,
                                    photo = StoredPhoto(photos, CardKey(1, "$index"), "reference"),
                                )
                            }
                        }
                        if (ticks > 0) Bar(remember { CardChanges(inputs, listOf(1L to widgets)) })
                    }
                }
            }
        }
        prepare()
    }

    @Composable
    private fun Bar(changes: CardChanges) {
        var text by remember { mutableStateOf("") }
        val mascot = rememberMascotState()
        Composer(
            wave = remember { BarWave(mascot) },
            text = text,
            onTextChange = { text = it },
            placeholder = SharedCopy.shared.ask.placeholder,
            onSend = {
                changes.messageOf(text)
                text = ""
            },
            onDictate = {},
            changes = composerChanges(changes, text),
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
        )
    }
}
