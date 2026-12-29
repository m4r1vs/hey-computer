package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Chat
import androidx.compose.material.icons.automirrored.rounded.DirectionsBike
import androidx.compose.material.icons.automirrored.rounded.DirectionsWalk
import androidx.compose.material.icons.automirrored.rounded.StickyNote2
import androidx.compose.material.icons.rounded.AccountTree
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Code
import androidx.compose.material.icons.rounded.DirectionsBus
import androidx.compose.material.icons.rounded.DirectionsCar
import androidx.compose.material.icons.rounded.Error
import androidx.compose.material.icons.rounded.Event
import androidx.compose.material.icons.rounded.Flight
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Lightbulb
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.Mail
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Place
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Psychology
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Repeat
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.TaskAlt
import androidx.compose.material.icons.rounded.Train
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material.icons.rounded.Warning
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.successColor
import io.github.m4r1vs.heycomputer.widget.CardIcon
import io.github.m4r1vs.heycomputer.widget.Tone

/** Null for the color that the text or icon has without a tone. */
@Composable
internal fun Tone.color(): Color? = when (this) {
    Tone.NEUTRAL -> null
    // Told apart by [icon].
    Tone.ACCENT, Tone.WARN -> MaterialTheme.colorScheme.primary
    Tone.GOOD -> successColor
    Tone.BAD -> MaterialTheme.colorScheme.error
}

/** Says what the color says, without it. */
internal val Tone.icon: ImageVector?
    get() = when (this) {
        Tone.NEUTRAL, Tone.ACCENT -> null
        Tone.GOOD -> Icons.Rounded.CheckCircle
        Tone.WARN -> Icons.Rounded.Warning
        Tone.BAD -> Icons.Rounded.Error
    }

private val Tone.word: String?
    get() = when (this) {
        Tone.NEUTRAL, Tone.ACCENT -> null
        Tone.GOOD -> SharedCopy.shared.card.good
        Tone.WARN -> SharedCopy.shared.card.warn
        Tone.BAD -> SharedCopy.shared.card.bad
    }

/** For something that has a tone and no word for it. Draws nothing without one. */
@Composable
internal fun ToneIcon(tone: Tone, modifier: Modifier = Modifier, size: Dp = 20.dp) {
    val icon = tone.icon ?: return
    Icon(icon, tone.word, modifier.size(size), tint = tone.color() ?: MaterialTheme.colorScheme.onSurfaceVariant)
}

internal val CardIcon.image: ImageVector
    get() = when (this) {
        CardIcon.CALENDAR -> Icons.Rounded.Event
        CardIcon.CLOCK -> Icons.Rounded.Schedule
        CardIcon.PLACE -> Icons.Rounded.Place
        CardIcon.PERSON -> Icons.Rounded.Person
        CardIcon.CHAT -> Icons.AutoMirrored.Rounded.Chat
        CardIcon.MAIL -> Icons.Rounded.Mail
        CardIcon.VIDEO -> Icons.Rounded.Videocam
        CardIcon.TRAIN -> Icons.Rounded.Train
        CardIcon.BUS -> Icons.Rounded.DirectionsBus
        CardIcon.TASK -> Icons.Rounded.TaskAlt
        CardIcon.CHECK -> Icons.Rounded.Check
        CardIcon.WARNING -> Icons.Rounded.Warning
        CardIcon.ERROR -> Icons.Rounded.Error
        CardIcon.INFO -> Icons.Rounded.Info
        CardIcon.LIGHT -> Icons.Rounded.Lightbulb
        CardIcon.MUSIC -> Icons.Rounded.MusicNote
        CardIcon.PLAY -> Icons.Rounded.PlayArrow
        CardIcon.LINK -> Icons.Rounded.Link
        CardIcon.CODE -> Icons.Rounded.Code
        CardIcon.BRANCH -> Icons.Rounded.AccountTree
        CardIcon.MEMORY -> Icons.Rounded.Psychology
        CardIcon.NOTE -> Icons.AutoMirrored.Rounded.StickyNote2
        CardIcon.WAY -> Icons.AutoMirrored.Rounded.DirectionsWalk
        CardIcon.BIKE -> Icons.AutoMirrored.Rounded.DirectionsBike
        CardIcon.CAR -> Icons.Rounded.DirectionsCar
        CardIcon.PLANE -> Icons.Rounded.Flight
        CardIcon.AGAIN -> Icons.Rounded.Repeat
        CardIcon.GLOBE -> Icons.Rounded.Public
    }
