package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.RowScope
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.ToggleButtonDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** One of [count] connected buttons in a row, of which one is chosen. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ChoiceButton(
    isChosen: Boolean,
    onChoose: () -> Unit,
    index: Int,
    count: Int,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    padding: Dp = 8.dp,
    content: @Composable RowScope.() -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    ToggleButton(
        checked = isChosen,
        onCheckedChange = { onChoose() },
        modifier = modifier,
        enabled = enabled,
        shapes = when (index) {
            // Alone in its line.
            0 if count == 1 -> ButtonGroupDefaults.connectedMiddleButtonShapes(
                shape = ButtonGroupDefaults.connectedButtonCheckedShape,
            )
            0 -> ButtonGroupDefaults.connectedLeadingButtonShapes()
            count - 1 -> ButtonGroupDefaults.connectedTrailingButtonShapes()
            else -> ButtonGroupDefaults.connectedMiddleButtonShapes()
        },
        // The default for a button that is not chosen is the color of the row it lies on.
        colors = ToggleButtonDefaults.colors(
            containerColor = colors.secondaryContainer,
            contentColor = colors.onSecondaryContainer,
        ),
        contentPadding = PaddingValues(horizontal = padding),
        content = content,
    )
}
