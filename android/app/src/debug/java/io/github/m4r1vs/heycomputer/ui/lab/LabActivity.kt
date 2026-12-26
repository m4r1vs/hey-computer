package io.github.m4r1vs.heycomputer.ui.lab

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme

/**
 * One Material 3 Expressive prototype on made-up content. The names are the keys of [PROTOTYPES].
 *
 *     adb root
 *     adb shell am start -S -n io.github.m4r1vs.heycomputer/.ui.lab.LabActivity --es view list
 */
class LabActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val name = intent.getStringExtra("view").orEmpty()
        val prototype = requireNotNull(PROTOTYPES[name]) { "No prototype \"$name\"" }
        // A state to start in, for the prototypes that have more than one.
        val state = intent.getStringExtra("state").orEmpty()
        setContent {
            HeyComputerTheme {
                Surface(Modifier.fillMaxSize()) { prototype(state) }
            }
        }
    }
}

private val PROTOTYPES: Map<String, @Composable (state: String) -> Unit> = mapOf(
    "list" to { LivingListPrototype(it) },
    "greeting" to { GreetingPrototype(it) },
    "question" to { QuestionPrototype(it) },
    "setup" to { SetupPrototype(it) },
    "type" to { TypePrototype(it) },
    "search" to { SearchPrototype(it) },
)
