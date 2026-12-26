package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.ToggleButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

/**
 * The type scale of the app at work, next to what it has today. The state is a view (`conversations`, `thread`,
 * `setup`, `specimen`, `probe`) and, behind slashes, how it starts: `today`, `de` for German content,
 * `reforma` for conversation titles in Reforma.
 */
@Composable
internal fun TypePrototype(state: String) {
    val parts = state.split('/')
    val options = parts.drop(1).toSet()
    // Components that take a role by themselves, like the steps, get it from here.
    MaterialTheme(typography = EditorialType) {
        when (parts.first()) {
            "specimen" -> TypeSpecimen()
            "probe" -> TypeProbe()
            else -> Comparison(startsNew = "today" !in options) {
                when (parts.first()) {
                    "thread" -> TypeThread(isGerman = "de" in options)
                    "setup" -> TypeSetup()
                    else -> TypeConversations(isGerman = "de" in options, reformaTitles = "reforma" in options)
                }
            }
        }
    }
}

@Composable
private fun Comparison(startsNew: Boolean, content: @Composable () -> Unit) {
    var isNew by rememberSaveable { mutableStateOf(startsNew) }
    CompositionLocalProvider(LocalTypeMorph provides rememberTypeMorph(isNew)) {
        Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
            content()
            TypeSwitch(
                isNew = isNew,
                onChange = { isNew = it },
                modifier = Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 12.dp),
            )
        }
    }
}

/** Not a part of the app: what the two versions are compared with. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun TypeSwitch(isNew: Boolean, onChange: (Boolean) -> Unit, modifier: Modifier = Modifier) {
    val type = MaterialTheme.typography
    Surface(modifier, CircleShape, MaterialTheme.colorScheme.surfaceContainerHighest, shadowElevation = 6.dp) {
        Row(
            Modifier.padding(8.dp).selectableGroup(),
            horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
        ) {
            for (choice in listOf(false, true)) {
                val isChosen = choice == isNew
                ToggleButton(
                    checked = isChosen,
                    onCheckedChange = { onChange(choice) },
                    modifier = Modifier.semantics { role = Role.RadioButton },
                    shapes = if (choice) {
                        ButtonGroupDefaults.connectedTrailingButtonShapes()
                    } else {
                        ButtonGroupDefaults.connectedLeadingButtonShapes()
                    },
                ) {
                    Text(
                        if (choice) "New type" else "Today",
                        style = if (isChosen) type.labelLargeEmphasized else type.labelLarge,
                    )
                }
            }
        }
    }
}
