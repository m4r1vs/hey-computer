package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.paddingFromBaseline
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.QuestionAnswer
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.markdown.AssistantMarkdown
import io.github.m4r1vs.heycomputer.markdown.JetBrainsMonoFontFamily
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.main.label
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import io.github.m4r1vs.heycomputer.ui.theme.successColor
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.TurnStatus

/*
 * The app's screens with their real sizes, colors and gaps. Every text names two styles: the one the
 * app uses today, copied from the screen in src/main, and the one it would get. Nothing else differs.
 */

private val old = TodayType

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val new = EditorialType

/** `LargeTopAppBar`, open. */
@Composable
private fun ScreenTitle(
    text: String,
    today: TextStyle,
    navigation: @Composable () -> Unit = {},
    actions: @Composable RowScope.() -> Unit,
) {
    Column(Modifier.statusBarsPadding()) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            navigation()
            Spacer(Modifier.weight(1f))
            actions()
        }
        Box(Modifier.heightIn(min = 88.dp).padding(horizontal = 16.dp), contentAlignment = Alignment.BottomStart) {
            MorphText(text, today, new.displaySmall, Modifier.paddingFromBaseline(bottom = 28.dp))
        }
    }
}

@Composable
private fun Back() = IconButton(onClick = {}) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back") }

@Composable
private fun Pill(color: Color, vertical: Int = 2, content: @Composable () -> Unit) =
    Surface(shape = CircleShape, color = color) {
        Box(Modifier.padding(horizontal = 8.dp, vertical = vertical.dp)) { content() }
    }

// ---- Conversations

@Composable
internal fun TypeConversations(isGerman: Boolean, reformaTitles: Boolean) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        ScreenTitle(
            text = SharedCopy.shared.sections.conversations,
            today = old.headlineMedium.copy(fontFamily = Reforma1969FontFamily),
        ) {
            IconButton(onClick = {}) { Icon(Icons.Rounded.Search, contentDescription = "Search conversations") }
            IconButton(onClick = {}) { Icon(Icons.Rounded.Settings, contentDescription = "Setup") }
        }
        Column(
            Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 96.dp).navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Section(SharedCopy.shared.sections.activeConversations, LabData.active.size)
            LabData.active.forEachIndexed { at, thread ->
                ActiveCard(if (isGerman) thread.copy(title = GERMAN[at]) else thread, reformaTitles, isGerman)
            }
            Section("History", LabData.history.size)
            LabData.history.forEachIndexed { at, item ->
                // The app does not know yet what was read. This one came in since.
                HistoryCard(if (isGerman) item.copy(title = GERMAN[at + 3]) else item, isUnread = at == 0, reformaTitles)
            }
        }
    }
}

private val GERMAN = listOf(
    "Überweisung für die Haftpflichtversicherungsbeiträge prüfen",
    "Drei Küchenangebote vergleichen und sagen, welches Straßenbauunternehmen etwas auslässt",
    "Geschwindigkeitsbegrenzungsänderung übersetzen",
    "Ärztliche Bescheinigung für Jörgs Kündigungsschutzklage",
    "Öffnungszeiten der Universitätsbibliothek",
    "Wärmepumpenfördermöglichkeiten",
    "Größere Übergangsjacke für Zoë",
)

/** What the alternative would be: Reforma as large as Roboto looks at 16 sp. */
private fun TextStyle.asListTitle(isAlternative: Boolean, isEmphasized: Boolean) = if (isAlternative) {
    new.headlineSmall.copy(
        fontSize = 19.sp,
        lineHeight = 24.sp,
        fontWeight = if (isEmphasized) FontWeight.Bold else FontWeight.Medium,
    )
} else {
    this
}

@Composable
private fun Section(title: String, count: Int) {
    val colors = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(top = 4.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        MorphText(title, old.titleSmall, new.headlineSmall, color = colors.onSurfaceVariant)
        Pill(colors.surfaceContainerHighest) { MorphText("$count", old.labelSmall, new.labelMedium) }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ActiveCard(thread: HistoryActiveThread, reformaTitle: Boolean, isGerman: Boolean) {
    val colors = MaterialTheme.colorScheme
    val needsInput = thread.status == TurnStatus.NEEDS_ATTENTION
    val (container, content) = when (thread.status) {
        TurnStatus.NEEDS_ATTENTION -> colors.tertiaryContainer to colors.onTertiaryContainer
        TurnStatus.RUNNING -> colors.primaryContainer to colors.onPrimaryContainer
        else -> colors.surfaceContainerHighest to colors.onSurfaceVariant
    }
    Surface(onClick = {}, Modifier.fillMaxWidth(), shape = ShapeDefaults.Large, color = colors.surfaceContainerHigh) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Pill(container, vertical = 3) {
                    val label = if (needsInput) new.labelMediumEmphasized else new.labelMedium
                    MorphText(thread.status.label, old.labelSmall, label, color = content)
                }
                MorphText(elapsed(thread.elapsedSecs), old.labelSmall, new.labelMedium, color = colors.onSurfaceVariant)
            }
            MorphText(
                text = thread.title,
                today = old.titleMedium.copy(fontWeight = FontWeight.Medium),
                new = (if (needsInput) new.titleMediumEmphasized else new.titleMedium).asListTitle(reformaTitle, needsInput)
                    .copy(localeList = if (isGerman) LocaleList("de") else null),
                maxLines = 2,
            )
            thread.pendingQuestion?.let { pending ->
                Surface(Modifier.fillMaxWidth(), ShapeDefaults.Medium, colors.tertiaryContainer) {
                    Row(Modifier.padding(10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(Icons.Rounded.QuestionAnswer, contentDescription = null, Modifier.size(18.dp))
                        MorphText(pending.question, old.bodySmall, new.bodyMedium, maxLines = 3)
                    }
                }
            } ?: thread.latestStatus?.let {
                MorphText(it, old.bodySmall, new.bodyMedium, color = colors.onSurfaceVariant, maxLines = 2)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun HistoryCard(item: HistoryItem, isUnread: Boolean, reformaTitle: Boolean) {
    val colors = MaterialTheme.colorScheme
    Surface(onClick = {}, Modifier.fillMaxWidth(), shape = ShapeDefaults.Large, color = colors.surfaceContainerLow) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val age = if (isUnread) new.labelMediumEmphasized else new.labelMedium
                MorphText(item.relativeTime, old.labelSmall, age, color = colors.onSurfaceVariant)
                Pill(colors.surfaceContainerHighest) {
                    val turns = if (item.turnCount == 1L) "1 turn" else "${item.turnCount} turns"
                    MorphText(turns, old.labelSmall, new.labelMedium, color = colors.onSurfaceVariant)
                }
            }
            val title = if (isUnread) new.titleMediumEmphasized else new.titleMedium
            MorphText(item.title, old.titleMedium, title.asListTitle(reformaTitle, isUnread), maxLines = 2)
            MorphText(item.requestPreview, old.bodySmall, new.bodyMedium, color = colors.onSurfaceVariant, maxLines = 2)
            if (item.answerPreview.isNotBlank()) {
                MorphText(item.answerPreview, old.bodySmall, new.bodyMedium, Modifier.padding(top = 2.dp), maxLines = 3)
            }
            item.errorPreview?.let {
                Surface(Modifier.fillMaxWidth(), ShapeDefaults.Medium, colors.errorContainer) {
                    MorphText(it, old.bodySmall, new.bodyMedium, Modifier.padding(12.dp), colors.onErrorContainer)
                }
            }
        }
    }
}

private fun elapsed(secs: Long) =
    if (secs < 60) "${secs}s" else "${secs / 60}m ${(secs % 60).toString().padStart(2, '0')}s"

// ---- Thread

@Composable
internal fun TypeThread(isGerman: Boolean) {
    val turns = LabData.thread.turns
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Back()
            MorphText(
                text = if (isGerman) GERMAN[0] else turns.first().request,
                today = old.titleMedium,
                new = if (isGerman) new.headlineSmall.copy(localeList = LocaleList("de")) else new.headlineSmall,
                modifier = Modifier.weight(1f).padding(horizontal = 4.dp, vertical = 4.dp),
                maxLines = 2,
            )
            IconButton(onClick = {}) { Icon(Icons.Rounded.Refresh, contentDescription = "Refresh conversation") }
        }
        Column(
            Modifier.verticalScroll(rememberScrollState())
                .padding(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 96.dp).navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(24.dp),
        ) {
            for (turn in turns) {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Surface(
                        Modifier.align(Alignment.End).widthIn(max = 320.dp),
                        ShapeDefaults.Large,
                        colors.surfaceContainerHighest,
                    ) {
                        MorphText(
                            turn.request,
                            old.bodyMedium,
                            new.bodyLarge,
                            Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                            color = colors.onSurface,
                        )
                    }
                    TurnSteps(turn.statusNotes)
                    // The one text with a scale of its own: the same in both.
                    AssistantMarkdown(turn.answer, streaming = false, Modifier.fillMaxWidth())
                    IconButton(onClick = {}, Modifier.offset(x = (-11).dp)) {
                        Icon(
                            Icons.Rounded.ContentCopy,
                            contentDescription = SharedCopy.shared.turn.copyAnswer,
                            modifier = Modifier.size(18.dp),
                            tint = colors.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

// ---- Setup

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun TypeSetup() {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        ScreenTitle("Setup", old.headlineMedium, navigation = { Back() }) {
            Surface(Modifier.padding(end = 8.dp), CircleShape, colors.secondaryContainer) {
                Row(
                    Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(Modifier.size(8.dp).background(successColor, CircleShape))
                    MorphText(SharedCopy.shared.status.connected, old.labelSmall, new.labelMedium, color = colors.onSurface)
                }
            }
        }
        Column(
            Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 96.dp).navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            SetupCard("Server Enrollment", Icons.Rounded.Security) {
                Surface(Modifier.fillMaxWidth(), ShapeDefaults.Large, colors.surfaceContainerHigh) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        KeyValue("Device Name", "My phone")
                        KeyValue("Device ID", "dev_0123456789abcdef", isCode = true)
                        KeyValue("Cert Expires", "2030-01-01 13:00")
                    }
                }
                Button(onClick = {}, Modifier.fillMaxWidth()) {
                    MorphText("Open Conversations", old.labelLarge, new.labelLargeEmphasized)
                }
            }
            SetupCard("Device Readiness") {
                Readiness(Icons.Rounded.Security, "Server Connection", "Connected", isReady = true)
                Readiness(Icons.Rounded.Mic, "Microphone Permission", "Needed for voice input", isReady = false)
                Readiness(Icons.Rounded.Notifications, "Notifications", "Granted", isReady = true)
            }
        }
    }
}

@Composable
private fun SetupCard(title: String, icon: ImageVector? = null, content: @Composable () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(Modifier.fillMaxWidth(), ShapeDefaults.ExtraLarge, colors.surfaceContainerLow) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (icon != null) Icon(icon, contentDescription = null, tint = colors.primary)
                MorphText(title, old.titleLarge, new.headlineSmall)
            }
            content()
        }
    }
}

@Composable
private fun KeyValue(label: String, value: String, isCode: Boolean = false) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        val color = MaterialTheme.colorScheme.onSurfaceVariant
        MorphText(label, old.labelMedium, new.bodyMedium, Modifier.alignByBaseline().padding(end = 12.dp), color)
        MorphText(
            text = value,
            today = if (isCode) old.bodySmall.copy(fontFamily = FontFamily.Monospace) else old.bodySmall,
            new = if (isCode) new.bodySmall.copy(fontFamily = JetBrainsMonoFontFamily) else new.bodyMedium,
            modifier = Modifier.alignByBaseline(),
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Readiness(icon: ImageVector, title: String, status: String, isReady: Boolean) {
    val colors = MaterialTheme.colorScheme
    Surface(Modifier.fillMaxWidth(), ShapeDefaults.Large, colors.surfaceContainerHigh) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Icon(icon, contentDescription = null, tint = colors.primary)
                Column(Modifier.weight(1f)) {
                    MorphText(
                        text = title,
                        today = old.titleSmall.copy(fontWeight = FontWeight.Medium),
                        new = if (isReady) new.titleMedium else new.titleMediumEmphasized,
                    )
                    MorphText(status, old.bodySmall, new.bodyMedium, color = colors.onSurfaceVariant)
                }
                Icon(
                    imageVector = if (isReady) Icons.Rounded.CheckCircle else Icons.Rounded.ErrorOutline,
                    contentDescription = null,
                    modifier = Modifier.size(22.dp),
                    tint = if (isReady) successColor else colors.onSurfaceVariant,
                )
            }
            if (!isReady) {
                FilledTonalButton(onClick = {}, Modifier.align(Alignment.End)) {
                    MorphText("Grant", old.labelLarge, new.labelLarge)
                }
            }
        }
    }
}
