package dev.harmonia.android

import org.junit.Assert.assertEquals
import org.junit.Test

class HarmoniaWindowInsetsHelperTest {
    @Test
    fun mergesSystemBarsAndDisplayCutoutsAcrossOrientations() {
        // Portrait punch-hole taller than status bar and 3-button bottom navigation
        val portrait = HarmoniaWindowInsetsHelper.computeLogicalInsets(
            systemTopPx = 72,
            systemBottomPx = 144,
            systemLeftPx = 0,
            systemRightPx = 0,
            cutoutTopPx = 108,
            cutoutBottomPx = 0,
            cutoutLeftPx = 0,
            cutoutRightPx = 0,
            imeBottomPx = 0,
            density = 3.0f
        )
        assertEquals(36.0f, portrait.topDp, 0.01f)
        assertEquals(48.0f, portrait.bottomDp, 0.01f)
        assertEquals(0.0f, portrait.leftDp, 0.01f)
        assertEquals(0.0f, portrait.rightDp, 0.01f)
        assertEquals(0.0f, portrait.imeBottomDp, 0.01f)

        // Landscape left cutout + right gesture inset + open IME keyboard
        val landscapeIme = HarmoniaWindowInsetsHelper.computeLogicalInsets(
            systemTopPx = 0,
            systemBottomPx = 60,
            systemLeftPx = 0,
            systemRightPx = 30,
            cutoutTopPx = 0,
            cutoutBottomPx = 0,
            cutoutLeftPx = 120,
            cutoutRightPx = 0,
            imeBottomPx = 780,
            density = 2.5f
        )
        assertEquals(0.0f, landscapeIme.topDp, 0.01f)
        assertEquals(24.0f, landscapeIme.bottomDp, 0.01f)
        assertEquals(48.0f, landscapeIme.leftDp, 0.01f)
        assertEquals(12.0f, landscapeIme.rightDp, 0.01f)
        assertEquals(312.0f, landscapeIme.imeBottomDp, 0.01f)
    }

    @Test
    fun clampsNegativePixelsAndInvalidDensitySafely() {
        val clamped = HarmoniaWindowInsetsHelper.computeLogicalInsets(
            systemTopPx = -10,
            systemBottomPx = -5,
            systemLeftPx = -1,
            systemRightPx = -2,
            cutoutTopPx = 24,
            cutoutBottomPx = 16,
            cutoutLeftPx = 0,
            cutoutRightPx = 0,
            imeBottomPx = -100,
            density = 0.0f
        )
        assertEquals(24.0f, clamped.topDp, 0.01f)
        assertEquals(16.0f, clamped.bottomDp, 0.01f)
        assertEquals(0.0f, clamped.leftDp, 0.01f)
        assertEquals(0.0f, clamped.rightDp, 0.01f)
        assertEquals(0.0f, clamped.imeBottomDp, 0.01f)
    }
}
