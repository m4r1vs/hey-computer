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
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.card.CardContent
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardAbilities
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey

/**
 * Cards of `tests/fixtures/widgets`, as they stand in an answer. `view` names them without `.json`, separated by `,`.
 *
 * - `replaced`: a newer card has taken their place.
 * - `answering`: an answer is on its way, so nothing can be sent.
 * - `actions`: false is an app that cannot ask the daemon to act.
 *
 *     adb shell am start -S -n io.github.m4r1vs.heycomputer/.ui.reference.CardReferenceActivity --es view hue_rooms
 */
class CardReferenceActivity : ComponentActivity() {
    private val inputs = CardInputs()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val cards = intent.getStringExtra("view").orEmpty().split(',').map { checkNotNull(Card.of(fixture(assets, it).view)) }
        val isReplaced = intent.getBooleanExtra("replaced", false)
        val abilities = CardAbilities(
            isAnswering = intent.getBooleanExtra("answering", false),
            hasDaemonActions = intent.getBooleanExtra("actions", true),
        )
        setContent {
            HeyComputerTheme {
                Surface(Modifier.fillMaxSize()) {
                    Column(
                        Modifier.verticalScroll(rememberScrollState()).safeDrawingPadding().imePadding().padding(16.dp),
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
                            )
                        }
                    }
                }
            }
        }
        prepare()
    }
}
