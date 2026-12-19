package io.github.bambi4k.oshootcleaner

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.unit.dp

/**
 * Soft bevel used by all non-VGUI themes.
 */
fun Modifier.bevel(theme: ThemeSpec): Modifier =
    this.background(
        Brush.verticalGradient(
            colors = listOf(
                theme.bevelHighlight.copy(alpha = 0.08f),
                Color.Transparent,
                theme.bevelShadow.copy(alpha = 0.10f)
            )
        )
    )

/**
 * Outer 1px border used by all non-VGUI themes.
 */
fun Modifier.borderOnly(theme: ThemeSpec, shape: RoundedCornerShape): Modifier =
    this.border(1.dp, theme.bevelBorder, shape)

/**
 * VGUI OUTSET border. Cache the draw lambda and theme colors until the
 * modifier's size or drawing dependencies change. The four edge colors and
 * 1px geometry intentionally match the original implementation.
 */
fun Modifier.vguiOutset(theme: ThemeSpec): Modifier = this
    .drawWithCache {
        val light = theme.bevelHighlight
        val dark = theme.bevelShadow
        val right = size.width - 1f
        val bottom = size.height - 1f
        val topLeft = Offset.Zero
        val topRight = Offset(size.width, 0f)
        val bottomLeft = Offset(0f, size.height)
        val bottomRight = Offset(size.width, size.height)

        onDrawWithContent {
            drawContent()
            drawLine(light, topLeft, topRight, 1f)
            drawLine(light, topLeft, bottomLeft, 1f)
            drawLine(dark, Offset(right, 0f), Offset(right, size.height), 1f)
            drawLine(dark, Offset(0f, bottom), Offset(size.width, bottom), 1f)
        }
    }

/**
 * VGUI INSET border. Uses the same cached geometry as OUTSET with the edge
 * colors reversed to preserve the original pressed/content-well appearance.
 */
fun Modifier.vguiInset(theme: ThemeSpec): Modifier = this
    .drawWithCache {
        val light = theme.bevelHighlight
        val dark = theme.bevelShadow
        val right = size.width - 1f
        val bottom = size.height - 1f
        val topLeft = Offset.Zero
        val topRight = Offset(size.width, 0f)
        val bottomLeft = Offset(0f, size.height)

        onDrawWithContent {
            drawContent()
            drawLine(dark, topLeft, topRight, 1f)
            drawLine(dark, topLeft, bottomLeft, 1f)
            drawLine(light, Offset(right, 0f), Offset(right, size.height), 1f)
            drawLine(light, Offset(0f, bottom), Offset(size.width, bottom), 1f)
        }
    }

/**
 * Theme-aware bevel dispatcher — always uses OUTSET for cards/buttons.
 */
fun ThemeSpec.themedBevel(shape: RoundedCornerShape): Modifier =
    if (id == "vgui") Modifier.vguiOutset(this)
    else Modifier.borderOnly(this, shape)

/**
 * Theme-aware surface brush.
 * VGUI uses a flat fill — no gradient.
 */
fun ThemeSpec.surfaceBrush(): Brush = SolidColor(bgSurface)

/**
 * Theme-aware inset for content wells (console, log, unavailability notes).
 */
fun ThemeSpec.insetBevel(): Modifier =
    if (id == "vgui") Modifier.vguiInset(this)
    else Modifier
