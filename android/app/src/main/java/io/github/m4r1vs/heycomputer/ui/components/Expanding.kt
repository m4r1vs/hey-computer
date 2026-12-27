package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription

/** Turns over when what is below it opens. */
@Composable
internal fun ExpandChevron(isExpanded: Boolean, modifier: Modifier = Modifier) {
    val turn by animateFloatAsState(
        if (isExpanded) 180f else 0f,
        MaterialTheme.motionScheme.fastSpatialSpec(),
        label = "chevron",
    )
    Icon(
        Icons.Rounded.ExpandMore,
        null,
        modifier.graphicsLayer { rotationZ = turn },
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** For what opens and closes something below it. */
internal fun Modifier.expands(isExpanded: Boolean): Modifier = semantics {
    role = Role.Button
    stateDescription = if (isExpanded) "Expanded" else "Collapsed"
}
