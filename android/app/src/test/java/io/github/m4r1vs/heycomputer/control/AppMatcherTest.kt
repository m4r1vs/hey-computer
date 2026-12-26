package io.github.m4r1vs.heycomputer.control

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AppMatcherTest {
    private val sampleApps = listOf(
        "Keep Notes" to "com.google.android.keep",
        "Notes" to "com.samsung.android.app.notes",
        "Clock" to "com.sec.android.app.clockpackage",
        "Google" to "com.google.android.googlequicksearchbox",
        "Maps" to "com.google.android.apps.maps",
        "Chrome" to "com.android.chrome",
    )

    @Test
    fun samsungNotesMatchesNotesPackageByTokens() {
        assertTrue(AppMatcher.matches("Samsung Notes", "Notes", "com.samsung.android.app.notes"))
        assertFalse(AppMatcher.matches("Samsung Notes", "Keep Notes", "com.google.android.keep"))
        assertEquals(
            "com.samsung.android.app.notes",
            AppMatcher.bestMatch("Samsung Notes", sampleApps)?.second,
        )
    }

    @Test
    fun googleMapsAndGoogleKeepResolveAcrossLabelAndPackage() {
        assertEquals(
            "com.google.android.apps.maps",
            AppMatcher.bestMatch("Google Maps", sampleApps)?.second,
        )
        assertEquals(
            "com.google.android.keep",
            AppMatcher.bestMatch("Google Keep", sampleApps)?.second,
        )
    }

    @Test
    fun exactLabelMatchBeatsPartialSubstring() {
        assertEquals(
            "com.samsung.android.app.notes",
            AppMatcher.bestMatch("Notes", sampleApps)?.second,
        )
        assertEquals(
            "com.google.android.googlequicksearchbox",
            AppMatcher.bestMatch("Google", sampleApps)?.second,
        )
    }

    @Test
    fun unmatchedMultiTokenReturnsNull() {
        assertNull(AppMatcher.bestMatch("Samsung Calendar", sampleApps))
    }
}
