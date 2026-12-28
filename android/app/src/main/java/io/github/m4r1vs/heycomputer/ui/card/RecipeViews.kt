package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Remove
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.widget.Amount
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardBlock
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardState
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.widget.hasAmountBeside
import io.github.m4r1vs.heycomputer.widget.splitWidths
import io.github.m4r1vs.heycomputer.widget.textOf

/** A small group of connected buttons with the number between them. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun StepperView(stepper: CardNode.Stepper, modifier: Modifier = Modifier) {
    val card = LocalCard.current
    val level = (card.value(stepper) as? InputValue.Level)?.level ?: stepper.value
    if (card.state != CardState.LIVE || stepper.max <= stepper.min) {
        Text(
            stepper.textOf(level),
            modifier,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            style = MaterialTheme.typography.labelLarge,
        )
        return
    }
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val style = MaterialTheme.typography.labelLargeEmphasized
    val canChange = card.canChange(stepper)
    fun step(by: Long) = card.change(stepper, InputValue.Level(level + by))
    Row(modifier, Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween), Alignment.CenterVertically) {
        StepButton(
            Icons.Rounded.Remove, "Less", canChange && level > stepper.min,
            ButtonGroupDefaults.connectedLeadingButtonShape, ButtonGroupDefaults.connectedLeadingButtonPressShape,
        ) { step(-1) }
        Surface(shape = RoundedCornerShape(8.dp), color = colors.secondaryContainer) {
            // As wide as its widest text, or the buttons would move away from the finger.
            val width = widestOf(stepper.texts, style)
            Box(Modifier.heightIn(min = STEPPER_HEIGHT).padding(horizontal = 10.dp).widthIn(min = width), Alignment.Center) {
                AnimatedContent(
                    level,
                    Modifier.semantics {
                        contentDescription = stepper.label
                        stateDescription = stepper.textOf(level)
                        liveRegion = LiveRegionMode.Polite
                    },
                    transitionSpec = {
                        val way = if (targetState > initialState) 1 else -1
                        (slideInVertically(motion.fastSpatialSpec()) { it * way / 2 } + fadeIn(motion.fastEffectsSpec()))
                            .togetherWith(
                                slideOutVertically(motion.fastSpatialSpec()) { -it * way / 2 } +
                                    fadeOut(motion.fastEffectsSpec()),
                            )
                    },
                    contentAlignment = Alignment.Center,
                    label = "step",
                ) { Text(stepper.textOf(it), color = colors.onSecondaryContainer, style = style, maxLines = 1) }
            }
        }
        StepButton(
            Icons.Rounded.Add, "More", canChange && level < stepper.max,
            ButtonGroupDefaults.connectedTrailingButtonShape, ButtonGroupDefaults.connectedTrailingButtonPressShape,
        ) { step(1) }
    }
}

private val STEPPER_HEIGHT = 40.dp

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun StepButton(
    icon: ImageVector,
    description: String,
    isEnabled: Boolean,
    shape: Shape,
    pressedShape: Shape,
    onClick: () -> Unit,
) = FilledTonalIconButton(
    onClick = onClick,
    shapes = IconButtonDefaults.shapes(shape, pressedShape),
    modifier = Modifier.size(STEPPER_HEIGHT),
    enabled = isEnabled,
) { Icon(icon, description, Modifier.size(20.dp)) }

/** Of the longest few: to measure all of them would take longer than to draw the card. */
@Composable
private fun widestOf(texts: List<String>, style: TextStyle): Dp {
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    return remember(texts, style, density, measurer) {
        val longest = texts.distinct().sortedByDescending(String::length).take(4)
        with(density) { (longest.maxOfOrNull { measurer.measure(it, style, softWrap = false).size.width } ?: 0).toDp() }
    }
}

/** How wide the amounts of the card's items are, the widest unit and number of all. So the titles begin in one line. */
internal val LocalAmountWidth = compositionLocalOf { 0.dp }

@Composable
internal fun amountWidthOf(card: Card): Dp {
    val texts = remember(card) {
        buildSet {
            card.walk { node ->
                val portion = (node as? CardNode.Item)?.portion ?: return@walk
                val each = portion.amounts.mapIndexed { index, amount ->
                    Amount(amount, portion.units.getOrNull(index)?.ifEmpty { null })
                }
                // By letters only about: "1¾ cups" is wider than "1¼ cups".
                addAll(each.distinct().sortedByDescending { it.number.length + it.unit.orEmpty().length }.take(3))
            }
        }
    }
    if (texts.isEmpty()) return 0.dp
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val density = LocalDensity.current
    val style = MaterialTheme.typography.bodyLarge
    val said = texts.map { amountText(it) }
    // A long one takes a second line.
    val most = LocalCardRoom.current.width * 0.32f
    return remember(texts, style, density, measurer, most) {
        with(density) { said.maxOf { measurer.measure(it, style, softWrap = false).size.width }.toDp() }.coerceAtMost(most.dp)
    }
}

@Composable
private fun amountText(amount: Amount): AnnotatedString {
    val strong = MaterialTheme.typography.bodyLargeEmphasized.toSpanStyle()
    val quiet = MaterialTheme.typography.bodyLarge.toSpanStyle().copy(color = MaterialTheme.colorScheme.onSurfaceVariant)
    return buildAnnotatedString {
        withStyle(strong) { append(amount.number) }
        amount.unit?.let { withStyle(quiet) { append("\u00A0$it") } }
    }
}

/** How much, and of what. An [item] without an amount keeps the place of it free. In large text one stands on the other. */
@Composable
internal fun PortionTitle(item: CardNode.Item, amount: Amount?, width: Dp) {
    val isBeside = LocalCardRoom.current.hasAmountBeside(width.value)
    val words = @Composable { modifier: Modifier ->
        Column(modifier) {
            Text(item.title, style = LocalTextStyle.current.copy(hyphens = Hyphens.Auto))
            if (!item.subtitle.isNullOrEmpty()) {
                Text(
                    item.subtitle!!,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
    }
    if (!isBeside) {
        Column {
            amount?.let { Text(amountText(it), style = MaterialTheme.typography.bodyLarge) }
            words(Modifier)
        }
        return
    }
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            amount?.let { amountText(it) } ?: AnnotatedString(""),
            Modifier.width(width).alignByBaseline(),
            style = MaterialTheme.typography.bodyLarge,
            textAlign = TextAlign.End,
        )
        words(Modifier.weight(1f).alignByBaseline())
    }
}

/** Large numbers at the side, and text to be read from a distance. */
@Composable
internal fun StepsView(steps: List<CardNode.Item>, isInRow: Boolean) {
    val type = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val inset = if (isInRow) 0.dp else LocalWordInset.current
    val aside = LocalDensity.current.run { type.headlineLarge.fontSize.toDp() } * if (steps.size > 9) 1.25f else 0.8f
    Column(Modifier.padding(horizontal = inset), Arrangement.spacedBy(18.dp)) {
        steps.forEachIndexed { index, step ->
            Row(Modifier.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(12.dp)) {
                Text(
                    "${index + 1}",
                    Modifier.width(aside).alignByBaseline(),
                    color = colors.primary,
                    style = type.headlineLarge.copy(fontFeatureSettings = "'lnum'"),
                    maxLines = 1,
                    softWrap = false,
                )
                Column(Modifier.weight(1f).alignByBaseline()) {
                    val text = step.subtitle
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(
                            step.title,
                            Modifier.weight(1f).alignByBaseline(),
                            color = colors.onSurface,
                            style = if (text.isNullOrEmpty()) type.bodyLarge else type.bodyLargeEmphasized,
                        )
                        if (!step.meta.isNullOrEmpty()) {
                            Text(
                                step.meta!!,
                                Modifier.alignByBaseline(),
                                color = colors.onSurfaceVariant,
                                style = type.labelLarge,
                            )
                        }
                    }
                    if (!text.isNullOrEmpty()) Text(text, color = colors.onSurface, style = type.bodyLarge)
                }
            }
        }
    }
}

/** One heading has a stepper beside it, and the one in the other column stands as high as that. */
internal val LocalHeadingHeight = compositionLocalOf { 0.dp }

/** On a phone that is held upright they stand below each other. */
@Composable
internal fun SplitView(parts: List<List<CardBlock>>, isInRow: Boolean) {
    val room = LocalCardRoom.current
    val widths = if (parts.size == 2) room.splitWidths() else null
    if (widths == null) {
        Column(verticalArrangement = Arrangement.spacedBy(BLOCK_GAP + PART_GAP)) {
            for (part in parts) Column(verticalArrangement = Arrangement.spacedBy(BLOCK_GAP)) { CardBlocks(part, isInRow) }
        }
        return
    }
    Row(horizontalArrangement = Arrangement.spacedBy((room.width - widths.first - widths.second).dp)) {
        parts.zip(widths.toList()) { part, width ->
            CompositionLocalProvider(
                LocalCardRoom provides room.copy(width = width),
                LocalHeadingHeight provides STEPPER_HEIGHT,
            ) {
                Column(Modifier.width(width.dp), Arrangement.spacedBy(BLOCK_GAP)) { CardBlocks(part, isInRow) }
            }
        }
    }
}
