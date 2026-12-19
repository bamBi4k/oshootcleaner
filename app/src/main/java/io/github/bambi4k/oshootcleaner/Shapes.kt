package io.github.bambi4k.oshootcleaner

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.unit.dp
import java.util.concurrent.ConcurrentHashMap

/**
 * Reuse immutable shapes across recompositions. Only the small set of
 * integer radii used by the UI is retained in this cache.
 */
private val roundedShapeCache = ConcurrentHashMap<Int, RoundedCornerShape>()
private val vguiSquareShape = RoundedCornerShape(0.dp)

/**
 * VGUI uses square corners; other themes retain their requested radius.
 */
fun ThemeSpec.cornerShape(radiusDp: Int): RoundedCornerShape =
    if (id == "vgui") {
        vguiSquareShape
    } else {
        roundedShapeCache.computeIfAbsent(radiusDp) { RoundedCornerShape(it.dp) }
    }
