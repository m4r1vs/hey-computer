package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonColors
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.main.SetupLoadingIndicator
import io.github.m4r1vs.heycomputer.widget.Access
import io.github.m4r1vs.heycomputer.widget.CardAction
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.Tone
import kotlinx.coroutines.delay

private const val WORKING_AFTER_MS = 300L

/** [isSmall] for those of one row. [isOnSelected] if that row has the color of tonal buttons. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun CardButtons(buttons: List<CardNode.Button>, isSmall: Boolean, isOnSelected: Boolean = false) {
    val card = LocalCard.current
    val shown = buttons.filter { card.accessTo(it.action) != Access.GONE }
    if (shown.isEmpty()) return
    // The touch targets are 48 dp high and keep the lines apart, unless large text fills them.
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(if (LocalCardRoom.current.fontScale > 1.3f) 8.dp else 0.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        shown.forEachIndexed { index, button ->
            CardButton(button, isSmall, weightOf(button, isSmall && index > 0, card.filled), isOnSelected)
        }
    }
}

/** Words without a container begin where the text above them does, in whichever line they are the first. */
private fun Modifier.startingWithWords(padding: Dp, inset: Dp) = layout { measurable, constraints ->
    val button = measurable.measure(constraints)
    layout(button.width, button.height) {
        val isFirst = coordinates?.positionInParent()?.x == 0f
        button.placeRelative(if (isFirst) (inset - padding).roundToPx() else 0, 0)
    }
}

private enum class ButtonWeight { FILLED, TONAL, TEXT }

private fun weightOf(button: CardNode.Button, isAside: Boolean, filled: String?): ButtonWeight = when {
    button.name == filled -> ButtonWeight.FILLED
    isAside || button.action is CardAction.Url -> ButtonWeight.TEXT
    else -> ButtonWeight.TONAL
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun CardButton(button: CardNode.Button, isSmall: Boolean, weight: ButtonWeight, isOnSelected: Boolean) {
    val card = LocalCard.current
    val height = if (isSmall) 32.dp else 40.dp
    // Words alone are how a link looks in a card.
    val icon = button.icon?.image.takeUnless { weight == ButtonWeight.TEXT && button.action is CardAction.Url }
    val isWorking = card.isWorking(button)
    var isLate by remember { mutableStateOf(false) }
    LaunchedEffect(isWorking) {
        // What is done at once needs no indicator.
        if (isWorking) delay(WORKING_AFTER_MS)
        isLate = isWorking
    }
    val colors = colorsOf(weight, button.tone, isOnSelected)
    val padding = ButtonDefaults.contentPaddingFor(height, hasStartIcon = icon != null || isLate)
    val inset = if (isSmall) 0.dp else LocalWordInset.current
    val start = padding.calculateStartPadding(LocalLayoutDirection.current)
    Button(
        onClick = { card.run(button) },
        shapes = ButtonDefaults.shapesFor(height),
        modifier = Modifier
            .then(if (weight == ButtonWeight.TEXT) Modifier.startingWithWords(start, inset) else Modifier)
            .heightIn(min = height),
        enabled = card.isReady(button),
        // It is not out of reach but at work.
        colors = if (isWorking) {
            colors.copy(disabledContainerColor = colors.containerColor, disabledContentColor = colors.contentColor)
        } else {
            colors
        },
        contentPadding = padding,
    ) {
        if (icon != null || isLate) {
            val size = Modifier.size(ButtonDefaults.iconSizeFor(height))
            if (isLate) {
                SetupLoadingIndicator(size, LocalContentColor.current)
            } else if (icon != null) {
                Icon(icon, null, size)
            }
            Spacer(Modifier.width(ButtonDefaults.iconSpacingFor(height)))
        }
        Text(
            button.label,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
            style = ButtonDefaults.textStyleFor(height),
        )
    }
}

@Composable
private fun colorsOf(weight: ButtonWeight, tone: Tone, isOnSelected: Boolean): ButtonColors {
    val colors = MaterialTheme.colorScheme
    val isBad = tone == Tone.BAD
    return when (weight) {
        ButtonWeight.FILLED -> ButtonDefaults.buttonColors()
        ButtonWeight.TEXT -> when {
            isBad -> ButtonDefaults.textButtonColors(contentColor = colors.error)
            isOnSelected -> ButtonDefaults.textButtonColors(contentColor = colors.onSecondaryContainer)
            else -> ButtonDefaults.textButtonColors()
        }
        ButtonWeight.TONAL -> when {
            isBad -> ButtonDefaults.filledTonalButtonColors(colors.errorContainer, colors.onErrorContainer)
            // The usual color is that of the row. This one is a step away from it in light and in dark.
            isOnSelected -> ButtonDefaults.filledTonalButtonColors(
                colors.onSecondaryContainer.copy(alpha = 0.12f).compositeOver(colors.secondaryContainer),
                colors.onSecondaryContainer,
            )
            else -> ButtonDefaults.filledTonalButtonColors()
        }
    }
}
