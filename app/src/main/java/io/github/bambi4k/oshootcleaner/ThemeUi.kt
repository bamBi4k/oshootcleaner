package io.github.bambi4k.oshootcleaner

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.OpenInNew
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Progress indicators use a fixed semantic palette across every app theme.
 * Theme colors remain responsible for surfaces, text and controls.
 */
object ProgressPalette {
    val primary = Color(0xFF3B82F6)
    val success = Color(0xFF22A06B)
    val warning = Color(0xFFE0A12D)
    val danger = Color(0xFFD64545)
    val neutral = Color(0xFF64748B)

    val storageApps = Color(0xFF3B82F6)
    val storageCache = Color(0xFFF08A3C)
    val storageMedia = Color(0xFF22A06B)
    val storageDownloads = Color(0xFFE0A12D)
    val storageOther = Color(0xFF64748B)

    fun batteryLevel(fraction: Float): Color = when {
        fraction <= 0.15f -> danger
        fraction <= 0.30f -> warning
        else -> success
    }
}

// NOTE: bevel(), borderOnly(), vguiBevel(), themedBevel(), and
// surfaceBrush() now live in Bevel.kt. Do not redeclare them here.

@Composable
fun SectionLabel(text: String, theme: ThemeSpec) {
    val isVgui = theme.id == "vgui"
    Text(
        text = text.uppercase(),
        color = if (isVgui) theme.accentMauve else theme.fontsSecondary,
        fontSize = 11.sp,
        fontWeight = if (isVgui) FontWeight.Normal else FontWeight.Bold,
        letterSpacing = if (isVgui) 0.6.sp else 1.2.sp,
        fontFamily = FontFamily.Default
    )
}

@Composable
fun StatCard(
    title: String,
    valueText: String,
    subtitle: String,
    fraction: Float,
    theme: ThemeSpec,
    barColor: Color = ProgressPalette.primary,
    onClick: (() -> Unit)? = null,
    infoTitleRes: Int? = null,
    infoBodyRes: Int? = null,
    compactHeader: Boolean = false
) {
    val shape = theme.cornerShape(16)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(theme.surfaceBrush())
            .then(theme.themedBevel(shape))
            .then(
                if (onClick != null) Modifier.clickable(onClick = onClick)
                else Modifier
            )
            .padding(if (theme.id == "vgui") 14.dp else 16.dp)
    ) {
        // Keep the info control anchored to the card's upper-right corner.
        Box(modifier = Modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .then(
                        if (infoTitleRes != null && infoBodyRes != null) {
                            Modifier.padding(end = 26.dp)
                        } else Modifier
                    ),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    title.uppercase(),
                    color = theme.fontsSecondary,
                    fontSize = if (compactHeader) 10.sp else 11.sp,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = if (compactHeader) 0.35.sp else 1.sp,
                    modifier = Modifier.weight(if (compactHeader) 0.42f else 0.44f),
                    maxLines = 2,
                    softWrap = true
                )

                Spacer(Modifier.width(6.dp))
                Text(
                    valueText,
                    color = theme.fontsHeadings,
                    fontSize = if (compactHeader) 13.sp else 15.sp,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier.weight(if (compactHeader) 0.58f else 0.56f),
                    maxLines = 2,
                    softWrap = true,
                    textAlign = TextAlign.End
                )
                if (onClick != null) {
                    Spacer(Modifier.width(if (compactHeader) 2.dp else 4.dp))
                    Icon(
                        imageVector = Icons.Filled.ChevronRight,
                        contentDescription = null,
                        tint = theme.fontsSecondary,
                        modifier = Modifier.size(if (compactHeader) 16.dp else 18.dp)
                    )
                }
            }

            if (infoTitleRes != null && infoBodyRes != null) {
                InfoGlyph(
                    titleRes = infoTitleRes,
                    bodyRes = infoBodyRes,
                    theme = theme,
                    modifier = Modifier.align(Alignment.TopEnd)
                )
            }
        }

        Spacer(Modifier.height(if (theme.id == "vgui") 6.dp else 10.dp))

        // ---- Progress bar ----
        val isVgui = theme.id == "vgui"
        val progressShape = if (isVgui) RoundedCornerShape(0.dp) else RoundedCornerShape(4.dp)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(8.dp)
                .clip(progressShape)
                .background(theme.bgCrust)
                .then(if (isVgui) theme.insetBevel() else Modifier)
                .semantics {
                    contentDescription = "$title: $valueText"
                    progressBarRangeInfo = ProgressBarRangeInfo(
                        fraction.coerceIn(0f, 1f),
                        0f..1f
                    )
                }
        ) {
            Box(
                modifier = Modifier
                    .fillMaxHeight()
                    .fillMaxWidth(fraction.coerceIn(0f, 1f))
                    .clip(progressShape)
                    .then(
                        if (isVgui) Modifier.background(barColor)
                        else Modifier.background(
                            Brush.horizontalGradient(
                                listOf(barColor.copy(alpha = 0.75f), barColor)
                            )
                        )
                    )
            )
        }

        Spacer(Modifier.height(if (theme.id == "vgui") 6.dp else 8.dp))

        // ---- Subtitle ----
        Text(
            subtitle,
            color = theme.fontsSecondary,
            fontSize = 11.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun PrimaryButton(
    label: String,
    theme: ThemeSpec,
    enabled: Boolean = true,
    leadingIcon: ImageVector? = null,
    onClick: () -> Unit
) {
    val shape = theme.cornerShape(14)
    val isVgui = theme.id == "vgui"

    val bgColor = when {
        !enabled -> theme.buttonDisabledBg
        isVgui -> theme.buttonPrimaryBg      // #615820 accent-dim
        else -> theme.buttonPrimaryBg
    }
    val textColor = when {
        !enabled -> theme.buttonDisabledText
        isVgui -> theme.buttonPrimaryText    // #C4B550 accent
        else -> theme.buttonPrimaryText
    }

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(bgColor)
            .then(if (isVgui) Modifier.vguiOutset(theme) else Modifier)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = if (isVgui) 12.dp else 16.dp),
        contentAlignment = Alignment.Center
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.Center
        ) {
            if (leadingIcon != null) {
                Icon(
                    imageVector = leadingIcon,
                    contentDescription = null,
                    tint = textColor,
                    modifier = Modifier.size(16.dp)
                )
                Spacer(Modifier.width(8.dp))
            }
            Text(
                text = label,
                color = textColor,
                fontWeight = FontWeight.Normal,
                fontSize = if (isVgui) 13.sp else 15.sp,
                letterSpacing = if (isVgui) 0.4.sp else 0.3.sp,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
fun SecondaryButton(
    label: String,
    theme: ThemeSpec,
    enabled: Boolean = true,
    onClick: () -> Unit
) {
    val shape = theme.cornerShape(14)
    val isVgui = theme.id == "vgui"

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(theme.buttonBg)      // --bg #4A5942
            .then(
                if (isVgui) Modifier.vguiOutset(theme)
                else Modifier.border(1.dp, theme.bevelBorder, shape)
            )
            .clickable(enabled = enabled, onClick = onClick)
            .padding(vertical = if (isVgui) 12.dp else 14.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(
            text = label,
            color = if (enabled) theme.fontsPrimary else theme.fontsSecondary.copy(alpha = 0.5f),
            fontWeight = FontWeight.Normal,
            fontSize = if (isVgui) 13.sp else 14.sp,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun ActionRow(
    label: String,
    theme: ThemeSpec,
    opensSystemSettings: Boolean = false,
    onClick: () -> Unit
) {
    val shape = theme.cornerShape(12)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(theme.surfaceBrush())
            .then(theme.themedBevel(shape))
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = if (theme.id == "vgui") 11.dp else 14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            label,
            color = theme.fontsPrimary,
            fontSize = 13.sp,
            modifier = Modifier.weight(1f),
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis
        )
        Icon(
            imageVector = if (opensSystemSettings) Icons.Filled.Settings else Icons.Filled.OpenInNew,
            contentDescription = null,
            tint = if (theme.id == "vgui") theme.fontsLinks else theme.buttonPrimaryBg,
            modifier = Modifier.size(18.dp)
        )
    }
    Spacer(Modifier.height(8.dp))
}

@Composable
fun ThemeSwitch(
    checked: Boolean,
    enabled: Boolean = true,
    theme: ThemeSpec,
    onCheckedChange: (Boolean) -> Unit
) {
    if (theme.id == "vgui") {
        Box(
            modifier = Modifier
                .size(48.dp)
                .toggleable(
                    value = checked,
                    enabled = enabled,
                    role = androidx.compose.ui.semantics.Role.Switch,
                    onValueChange = onCheckedChange
                ),
            contentAlignment = Alignment.Center
        ) {
            Box(
                modifier = Modifier
                    .size(width = 36.dp, height = 20.dp)
                    .clip(RoundedCornerShape(0.dp))
                    .background(if (checked) theme.buttonHover else theme.bgCrust)
                    .then(if (checked) Modifier.vguiOutset(theme) else theme.insetBevel())
                    .padding(2.dp),
                contentAlignment = if (checked) Alignment.CenterEnd else Alignment.CenterStart
            ) {
                Box(
                    modifier = Modifier
                        .size(width = 12.dp, height = 14.dp)
                        .background(if (checked) theme.fontsLinks else theme.bgBase)
                        .vguiOutset(theme)
                )
            }
        }
    } else {
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            enabled = enabled,
            colors = SwitchDefaults.colors(
                checkedThumbColor = theme.buttonPrimaryText,
                checkedTrackColor = theme.buttonPrimaryBg,
                uncheckedThumbColor = theme.fontsSecondary,
                uncheckedTrackColor = theme.bgCrust,
                disabledCheckedThumbColor = theme.fontsSecondary,
                disabledCheckedTrackColor = theme.bgCrust,
                disabledUncheckedThumbColor = theme.fontsSecondary.copy(alpha = 0.5f),
                disabledUncheckedTrackColor = theme.bgCrust
            )
        )
    }
}

@Composable
fun ToggleRow(
    label: String,
    description: String,
    checked: Boolean,
    enabled: Boolean,
    theme: ThemeSpec,
    onToggle: (Boolean) -> Unit
) {
    val shape = theme.cornerShape(12)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(theme.surfaceBrush())
            .then(theme.themedBevel(shape))
            .padding(horizontal = 14.dp, vertical = if (theme.id == "vgui") 10.dp else 12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(Modifier.weight(1f)) {
            Text(
                label,
                color = if (enabled) theme.fontsPrimary else theme.fontsSecondary.copy(alpha = 0.55f),
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium
            )
            Spacer(Modifier.height(2.dp))
            Text(
                description,
                color = theme.fontsSecondary,
                fontSize = 11.sp,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis
            )
        }
        Spacer(Modifier.width(12.dp))
        ThemeSwitch(
            checked = checked,
            enabled = enabled,
            theme = theme,
            onCheckedChange = onToggle
        )
    }
    Spacer(Modifier.height(8.dp))
}