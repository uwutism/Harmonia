package dev.harmonia.android

import kotlin.math.max

data class LogicalWindowInsets(
    val topDp: Float,
    val bottomDp: Float,
    val leftDp: Float,
    val rightDp: Float,
    val imeBottomDp: Float
)

/**
 * Pure pixel-to-dp conversion for Android WindowInsets (system bars, display cutouts, and IME).
 * Isolated here so inset and cutout math is deterministic and JUnit-testable off-device.
 */
object HarmoniaWindowInsetsHelper {
    @JvmStatic
    fun computeLogicalInsets(
        systemTopPx: Int,
        systemBottomPx: Int,
        systemLeftPx: Int,
        systemRightPx: Int,
        cutoutTopPx: Int,
        cutoutBottomPx: Int,
        cutoutLeftPx: Int,
        cutoutRightPx: Int,
        imeBottomPx: Int,
        density: Float
    ): LogicalWindowInsets {
        val safeDensity = if (density.isFinite() && density >= 1.0f) density else 1.0f
        val topPx = max(systemTopPx.coerceAtLeast(0), cutoutTopPx.coerceAtLeast(0))
        val bottomPx = max(systemBottomPx.coerceAtLeast(0), cutoutBottomPx.coerceAtLeast(0))
        val leftPx = max(systemLeftPx.coerceAtLeast(0), cutoutLeftPx.coerceAtLeast(0))
        val rightPx = max(systemRightPx.coerceAtLeast(0), cutoutRightPx.coerceAtLeast(0))
        val imePx = imeBottomPx.coerceAtLeast(0)

        return LogicalWindowInsets(
            topDp = topPx / safeDensity,
            bottomDp = bottomPx / safeDensity,
            leftDp = leftPx / safeDensity,
            rightDp = rightPx / safeDensity,
            imeBottomDp = imePx / safeDensity
        )
    }
}
