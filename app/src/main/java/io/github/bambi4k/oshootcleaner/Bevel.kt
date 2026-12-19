package io.github.bambi4k.oshootcleaner

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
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
 * Diagnostic A/B variant: replace the four-edge custom draw pass with a
 * single native Compose border. This preserves a clear card boundary while
 * removing the per-surface drawWithContent callback.
 */
fun Modifier.vguiOutset(theme: ThemeSpec): Modifier =
    this.border(1.dp, theme.bevelBorder)

/**
 * Diagnostic A/B variant for inset surfaces. A uniform native border keeps
 * the surface boundary visible without the custom four-edge draw pass.
 */
fun Modifier.vguiInset(theme: ThemeSpec): Modifier =
    this.border(1.dp, theme.bevelBorder)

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
