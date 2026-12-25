package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.scaleIn
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** For what is mostly there at once: an indicator that is gone again right away is only a flash. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun LateLoadingIndicator(modifier: Modifier = Modifier) {
    var isLate by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(LATE_MS)
        isLate = true
    }
    Box(modifier.size(48.dp)) {
        AnimatedVisibility(
            visible = isLate,
            // Slowly, so that one that comes just before the content is hardly seen either.
            enter = fadeIn(MaterialTheme.motionScheme.slowEffectsSpec()) +
                scaleIn(MaterialTheme.motionScheme.slowSpatialSpec(), initialScale = 0.5f),
        ) {
            LoadingIndicator()
        }
    }
}

private const val LATE_MS = 500L
