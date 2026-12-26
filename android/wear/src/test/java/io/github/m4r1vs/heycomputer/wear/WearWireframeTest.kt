package io.github.m4r1vs.heycomputer.wear

import org.junit.Assert.assertEquals
import org.junit.Test

class WearWireframeTest {
    @Test
    fun formatDeviceSummaryUsesModelAndApi() {
        assertEquals("SM-L310 · API 36", formatDeviceSummary("SM-L310", 36))
    }

    @Test
    fun formatDeviceSummaryFallsBackWhenModelBlank() {
        assertEquals("Wear OS · API 34", formatDeviceSummary("   ", 34))
    }
}
