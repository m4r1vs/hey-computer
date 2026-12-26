package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp

/** The scale on one page. Each line is set in the role it names: the first word as it is, the second emphasized. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun TypeSpecimen() {
    val type = MaterialTheme.typography
    // One page as long as the size of the text allows it.
    BoxWithConstraints(Modifier.fillMaxSize().systemBarsPadding()) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).padding(horizontal = 16.dp, vertical = 4.dp),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            Family("Reforma 1969", "Blanca above 40, Gris below; emphasized", "Negra")
            Role("Display", "Large", type.displayLarge, type.displayLargeEmphasized)
            Role("Display", "Medium", type.displayMedium, type.displayMediumEmphasized)
            Role("Display", "Small", type.displaySmall, type.displaySmallEmphasized, "Screen")
            HorizontalDivider()
            Role("Headline", "Large", type.headlineLarge, type.headlineLargeEmphasized)
            Role("Headline", "Medium", type.headlineMedium, type.headlineMediumEmphasized)
            Role("Headline", "Small", type.headlineSmall, type.headlineSmallEmphasized, "Section, card, thread")
            HorizontalDivider()
            Family("Roboto", "Medium, in Body Regular; emphasized", "Bold, in Body SemiBold")
            Role("Title", "Large", type.titleLarge, type.titleLargeEmphasized)
            Role("Title", "Medium", type.titleMedium, type.titleMediumEmphasized, "Conversation, setting")
            Role("Title", "Small", type.titleSmall, type.titleSmallEmphasized)
            HorizontalDivider()
            Role("Body", "Large", type.bodyLarge, type.bodyLargeEmphasized, "Prompt")
            Role("Body", "Medium", type.bodyMedium, type.bodyMediumEmphasized, "Preview, question, value")
            Role("Body", "Small", type.bodySmall, type.bodySmallEmphasized, "Step")
            HorizontalDivider()
            Role("Label", "Large", type.labelLarge, type.labelLargeEmphasized, "Button")
            Role("Label", "Medium", type.labelMedium, type.labelMediumEmphasized, "Status, time, count")
            Role("Label", "Small", type.labelSmall, type.labelSmallEmphasized)
        }
    }
}

/** The font of the roles below, and its cut for the plain and for the emphasized word. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Family(name: String, plain: String, emphasized: String) {
    val type = MaterialTheme.typography
    Text(
        buildAnnotatedString {
            withStyle(SpanStyle(color = MaterialTheme.colorScheme.primary)) { append(name) }
            append("   $plain ")
            withStyle(type.labelMediumEmphasized.toSpanStyle()) { append(emphasized) }
        },
        style = type.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** [use] is what the app sets in it. The roles without one are not needed yet. */
@Composable
private fun Role(role: String, size: String, style: TextStyle, emphasized: TextStyle, use: String = "") {
    val muted = SpanStyle(color = MaterialTheme.colorScheme.onSurfaceVariant)
    // The note goes below where larger text leaves it no room.
    FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(
            buildAnnotatedString {
                append("$role ")
                withStyle(emphasized.toSpanStyle()) { append(size) }
            },
            Modifier.alignByBaseline(),
            style = style,
        )
        Text(
            buildAnnotatedString {
                append("$use    ")
                withStyle(muted) { append("${style.fontSize.value.toInt()}/${style.lineHeight.value.toInt()}") }
            },
            Modifier.alignByBaseline(),
            style = MaterialTheme.typography.labelMedium,
        )
    }
}

/** For choosing: cuts, italics and figures next to each other, and German where it is hard. */
@Composable
internal fun TypeProbe() {
    val type = MaterialTheme.typography
    Column(Modifier.fillMaxSize().systemBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp)) {
        for (weight in listOf(FontWeight.Normal, FontWeight.Medium, FontWeight.Bold)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.Bottom) {
                Text("Conversations", style = type.displaySmall.copy(fontWeight = weight))
                Text("Setup", style = type.displaySmall.copy(fontWeight = weight, fontStyle = FontStyle.Italic))
            }
        }
        for (style in listOf(type.headlineSmall, type.headlineSmall.copy(fontStyle = FontStyle.Italic))) {
            Text("Plan the ride at 08:55 for 10 of 1969", style = style)
            Text("Plan the ride at 08:55 for 10 of 1969", style = style.copy(fontFeatureSettings = "'lnum'"))
        }
        Text("Active Conversations, History", style = type.headlineSmall.copy(fontWeight = FontWeight.Normal))
        Text("3m 04s  11m 47s  08:52", style = type.headlineSmall)
        Text("3m 04s  11m 47s  08:52", style = type.labelMedium)
        Spacer(Modifier.height(12.dp))
        for (style in listOf(type.displaySmall, type.headlineMedium, type.headlineSmall)) {
            Text("Rechtsschutzversicherungsgesellschaften prüfen Übergänge für Ärzte", style = style)
            HorizontalDivider(Modifier.padding(vertical = 4.dp))
        }
        Text(
            "Rechtsschutzversicherungsgesellschaften prüfen",
            style = type.displaySmall.merge(SpanStyle(localeList = androidx.compose.ui.text.intl.LocaleList("de-DE"))),
        )
    }
}
