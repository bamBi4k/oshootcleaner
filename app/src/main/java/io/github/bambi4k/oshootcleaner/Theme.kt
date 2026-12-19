package io.github.bambi4k.oshootcleaner

import android.content.Context
import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor

enum class ThemeMode { DAY, DARK }

@Immutable
data class ThemeSpec(
    val id: String,
    val displayName: String,
    val mode: ThemeMode,

    val fontsPrimary: Color,
    val fontsSecondary: Color,
    val fontsHeadings: Color,
    val fontsLinks: Color,
    val fontsCode: Color,

    val bgBase: Color,
    val bgMantle: Color,
    val bgCrust: Color,
    val bgSurface: Color,
    val bgOverlay: Color,

    val buttonBg: Color,
    val buttonText: Color,
    val buttonPrimaryBg: Color,
    val buttonPrimaryText: Color,
    val buttonHover: Color,
    val buttonActive: Color,
    val buttonDisabledBg: Color,
    val buttonDisabledText: Color,

    val bevelHighlight: Color,
    val bevelShadow: Color,
    val bevelBorder: Color,

    val consoleBg: Color,
    val consoleText: Color,
    val consolePrompt: Color,
    val consoleError: Color,
    val consoleWarning: Color,
    val consoleSuccess: Color,
    val consoleInfo: Color,

    val accentMauve: Color,
    val accentPink: Color,
    val accentPeach: Color,
    val accentYellow: Color,
    val accentGreen: Color,
    val accentTeal: Color,
    val accentSky: Color,
    val accentLavender: Color
) {
    // ThemeCatalog instances are long-lived. Cache the immutable surface
    // brush so tab recompositions do not allocate a new SolidColor wrapper.
    private val cachedSurfaceBrush: Brush by lazy(LazyThreadSafetyMode.NONE) {
        SolidColor(bgSurface)
    }

    private val cachedBevelBrush: Brush by lazy(LazyThreadSafetyMode.NONE) {
        Brush.verticalGradient(
            colors = listOf(
                bevelHighlight.copy(alpha = 0.08f),
                Color.Transparent,
                bevelShadow.copy(alpha = 0.10f)
            )
        )
    }

    fun surfaceBrush(): Brush = cachedSurfaceBrush

    fun bevelBrush(): Brush = cachedBevelBrush
}

object ThemeCatalog {

    val latte = ThemeSpec(
        id = "latte", displayName = "Latte", mode = ThemeMode.DAY,
        fontsPrimary = Color(0xFF4C4F69), fontsSecondary = Color(0xFF6C6F85),
        fontsHeadings = Color(0xFF3B3D52), fontsLinks = Color(0xFF1E66F5), fontsCode = Color(0xFFD20F39),
        bgBase = Color(0xFFEFF1F5), bgMantle = Color(0xFFE6E9EF), bgCrust = Color(0xFFDCE0E8),
        bgSurface = Color(0xFFCCD0DA), bgOverlay = Color(0xFFBCC0CC),
        buttonBg = Color(0xFFACB0BE), buttonText = Color(0xFF4C4F69),
        buttonPrimaryBg = Color(0xFF1E66F5), buttonPrimaryText = Color(0xFFEFF1F5),
        buttonHover = Color(0xFF7287FD), buttonActive = Color(0xFF04A5E5),
        buttonDisabledBg = Color(0xFFCCD0DA), buttonDisabledText = Color(0xFF9CA0B0),
        bevelHighlight = Color(0xFFFFFFFF), bevelShadow = Color(0xFFBCC0CC), bevelBorder = Color(0xFFACB0BE),
        consoleBg = Color(0xFFE6E9EF), consoleText = Color(0xFF4C4F69), consolePrompt = Color(0xFF40A02B),
        consoleError = Color(0xFFD20F39), consoleWarning = Color(0xFFDF8E1D),
        consoleSuccess = Color(0xFF40A02B), consoleInfo = Color(0xFF1E66F5),
        accentMauve = Color(0xFF8839EF), accentPink = Color(0xFFEA76CB), accentPeach = Color(0xFFFE640B),
        accentYellow = Color(0xFFDF8E1D), accentGreen = Color(0xFF40A02B), accentTeal = Color(0xFF179299),
        accentSky = Color(0xFF04A5E5), accentLavender = Color(0xFF7287FD)
    )

    val frappe = ThemeSpec(
        id = "frappe", displayName = "Matcha", mode = ThemeMode.DARK,
        fontsPrimary = Color(0xFFC6D0F5), fontsSecondary = Color(0xFFB5BFE2),
        fontsHeadings = Color(0xFFDCE2F7), fontsLinks = Color(0xFF8CAAEE), fontsCode = Color(0xFFE78284),
        bgBase = Color(0xFF303446), bgMantle = Color(0xFF292C3C), bgCrust = Color(0xFF232634),
        bgSurface = Color(0xFF414559), bgOverlay = Color(0xFF51576D),
        buttonBg = Color(0xFF51576D), buttonText = Color(0xFFC6D0F5),
        buttonPrimaryBg = Color(0xFFA6D189), buttonPrimaryText = Color(0xFF232634),
        buttonHover = Color(0xFF85C1DC), buttonActive = Color(0xFF99D1DB),
        buttonDisabledBg = Color(0xFF414559), buttonDisabledText = Color(0xFF737994),
        bevelHighlight = Color(0xFF626880), bevelShadow = Color(0xFF232634), bevelBorder = Color(0xFF51576D),
        consoleBg = Color(0xFF292C3C), consoleText = Color(0xFFC6D0F5), consolePrompt = Color(0xFFA6D189),
        consoleError = Color(0xFFE78284), consoleWarning = Color(0xFFE5C890),
        consoleSuccess = Color(0xFFA6D189), consoleInfo = Color(0xFF8CAAEE),
        accentMauve = Color(0xFFCA9EE6), accentPink = Color(0xFFF4B8E4), accentPeach = Color(0xFFEF9F76),
        accentYellow = Color(0xFFE5C890), accentGreen = Color(0xFFA6D189), accentTeal = Color(0xFF81C8BE),
        accentSky = Color(0xFF99D1DB), accentLavender = Color(0xFFBABBF1)
    )

    val macchiato = ThemeSpec(
        id = "macchiato", displayName = "Sakura", mode = ThemeMode.DARK,
        fontsPrimary = Color(0xFFCAD3F5), fontsSecondary = Color(0xFFB8C0E0),
        fontsHeadings = Color(0xFFE1E6FA), fontsLinks = Color(0xFF8AADF4), fontsCode = Color(0xFFED8796),
        bgBase = Color(0xFF24273A), bgMantle = Color(0xFF1E2030), bgCrust = Color(0xFF181926),
        bgSurface = Color(0xFF363A4F), bgOverlay = Color(0xFF494D64),
        buttonBg = Color(0xFF494D64), buttonText = Color(0xFFCAD3F5),
        buttonPrimaryBg = Color(0xFFF5BDE6), buttonPrimaryText = Color(0xFF181926),
        buttonHover = Color(0xFF7DC4E4), buttonActive = Color(0xFF91D7E3),
        buttonDisabledBg = Color(0xFF363A4F), buttonDisabledText = Color(0xFF6E738D),
        bevelHighlight = Color(0xFF5B6078), bevelShadow = Color(0xFF181926), bevelBorder = Color(0xFF494D64),
        consoleBg = Color(0xFF1E2030), consoleText = Color(0xFFCAD3F5), consolePrompt = Color(0xFFA6DA95),
        consoleError = Color(0xFFED8796), consoleWarning = Color(0xFFEED49F),
        consoleSuccess = Color(0xFFA6DA95), consoleInfo = Color(0xFF8AADF4),
        accentMauve = Color(0xFFC6A0F6), accentPink = Color(0xFFF5BDE6), accentPeach = Color(0xFFF5A97F),
        accentYellow = Color(0xFFEED49F), accentGreen = Color(0xFFA6DA95), accentTeal = Color(0xFF8BD5CA),
        accentSky = Color(0xFF91D7E3), accentLavender = Color(0xFFB7BDF8)
    )

    val mocha = ThemeSpec(
        id = "mocha", displayName = "Lavender", mode = ThemeMode.DARK,
        fontsPrimary = Color(0xFFCDD6F4), fontsSecondary = Color(0xFFBAC2DE),
        fontsHeadings = Color(0xFFE4E9FC), fontsLinks = Color(0xFF89B4FA), fontsCode = Color(0xFFF38BA8),
        bgBase = Color(0xFF1E1E2E), bgMantle = Color(0xFF181825), bgCrust = Color(0xFF11111B),
        bgSurface = Color(0xFF313244), bgOverlay = Color(0xFF45475A),
        buttonBg = Color(0xFF45475A), buttonText = Color(0xFFCDD6F4),
        buttonPrimaryBg = Color(0xFFCBA6F7), buttonPrimaryText = Color(0xFF11111B),
        buttonHover = Color(0xFF74C7EC), buttonActive = Color(0xFF89DCEB),
        buttonDisabledBg = Color(0xFF313244), buttonDisabledText = Color(0xFF6C7086),
        bevelHighlight = Color(0xFF585B70), bevelShadow = Color(0xFF11111B), bevelBorder = Color(0xFF45475A),
        consoleBg = Color(0xFF181825), consoleText = Color(0xFFCDD6F4), consolePrompt = Color(0xFFA6E3A1),
        consoleError = Color(0xFFF38BA8), consoleWarning = Color(0xFFF9E2AF),
        consoleSuccess = Color(0xFFA6E3A1), consoleInfo = Color(0xFF89B4FA),
        accentMauve = Color(0xFFCBA6F7), accentPink = Color(0xFFF5C2E7), accentPeach = Color(0xFFFAB387),
        accentYellow = Color(0xFFF9E2AF), accentGreen = Color(0xFFA6E3A1), accentTeal = Color(0xFF94E2D5),
        accentSky = Color(0xFF89DCEB), accentLavender = Color(0xFFB4BEFE)
    )

    val monoLight = ThemeSpec(
        id = "mono_light", displayName = "Mono", mode = ThemeMode.DAY,
        fontsPrimary = Color(0xFF1A1A1A), fontsSecondary = Color(0xFF5A5A5A),
        fontsHeadings = Color(0xFF000000), fontsLinks = Color(0xFF333333), fontsCode = Color(0xFF333333),
        bgBase = Color(0xFFFAFAFA), bgMantle = Color(0xFFF0F0F0), bgCrust = Color(0xFFE4E4E4),
        bgSurface = Color(0xFFFFFFFF), bgOverlay = Color(0xFFD0D0D0),
        buttonBg = Color(0xFFE0E0E0), buttonText = Color(0xFF1A1A1A),
        buttonPrimaryBg = Color(0xFF333333), buttonPrimaryText = Color(0xFFFFFFFF),
        buttonHover = Color(0xFF555555), buttonActive = Color(0xFF1A1A1A),
        buttonDisabledBg = Color(0xFFE8E8E8), buttonDisabledText = Color(0xFFAAAAAA),
        bevelHighlight = Color(0xFFFFFFFF), bevelShadow = Color(0xFFD0D0D0), bevelBorder = Color(0xFFC0C0C0),
        consoleBg = Color(0xFFF0F0F0), consoleText = Color(0xFF1A1A1A), consolePrompt = Color(0xFF333333),
        consoleError = Color(0xFF8B0000), consoleWarning = Color(0xFF7A5C00),
        consoleSuccess = Color(0xFF2F5C2F), consoleInfo = Color(0xFF333333),
        accentMauve = Color(0xFF666666), accentPink = Color(0xFF777777), accentPeach = Color(0xFF888888),
        accentYellow = Color(0xFF999999), accentGreen = Color(0xFF555555), accentTeal = Color(0xFF4D4D4D),
        accentSky = Color(0xFF5A5A5A), accentLavender = Color(0xFF707070)
    )

    val monoDark = ThemeSpec(
        id = "mono_dark", displayName = "Mono", mode = ThemeMode.DARK,
        fontsPrimary = Color(0xFFE8E8E8), fontsSecondary = Color(0xFF9A9A9A),
        fontsHeadings = Color(0xFFFFFFFF), fontsLinks = Color(0xFFD0D0D0), fontsCode = Color(0xFFB0B0B0),
        bgBase = Color(0xFF0A0A0A), bgMantle = Color(0xFF141414), bgCrust = Color(0xFF000000),
        bgSurface = Color(0xFF1A1A1A), bgOverlay = Color(0xFF2A2A2A),
        buttonBg = Color(0xFF2A2A2A), buttonText = Color(0xFFE8E8E8),
        buttonPrimaryBg = Color(0xFFE8E8E8), buttonPrimaryText = Color(0xFF0A0A0A),
        buttonHover = Color(0xFFCFCFCF), buttonActive = Color(0xFFFFFFFF),
        buttonDisabledBg = Color(0xFF1F1F1F), buttonDisabledText = Color(0xFF5A5A5A),
        bevelHighlight = Color(0xFF3A3A3A), bevelShadow = Color(0xFF000000), bevelBorder = Color(0xFF2E2E2E),
        consoleBg = Color(0xFF141414), consoleText = Color(0xFFE8E8E8), consolePrompt = Color(0xFFCFCFCF),
        consoleError = Color(0xFFFF6B6B), consoleWarning = Color(0xFFE8C878),
        consoleSuccess = Color(0xFF8FD98F), consoleInfo = Color(0xFFCFCFCF),
        accentMauve = Color(0xFFB8B8B8), accentPink = Color(0xFFC0C0C0), accentPeach = Color(0xFFAAAAAA),
        accentYellow = Color(0xFFD0D0D0), accentGreen = Color(0xFF909090), accentTeal = Color(0xFFA0A0A0),
        accentSky = Color(0xFFB0B0B0), accentLavender = Color(0xFFBFBFBF)
    )

    // ====================================================================
// VGUI — exact colors from guh.txt (Overlay Configurator stylesheet).
// ====================================================================
    val vgui = ThemeSpec(
        id = "vgui",
        displayName = "VGUI",
        mode = ThemeMode.DARK,

        // Fonts
        fontsPrimary   = Color(0xFFDEDFD6),  // --text
        fontsSecondary = Color(0xFFD8DED3),  // --secondary-text
        fontsHeadings  = Color(0xFFFFFFFF),  // .cfg-title-text uses #fff
        fontsLinks     = Color(0xFFC4B550),  // --accent
        fontsCode      = Color(0xFFC4B550),

        // Backgrounds
        bgBase    = Color(0xFF4A5942),  // --bg
        bgMantle  = Color(0xFF3E4637),
        bgCrust   = Color(0xFF3E4637),  // --secondary-bg
        bgSurface = Color(0xFF3E4637),  // --secondary-bg
        bgOverlay = Color(0xFF5A6A50),  // --scrollbar-track

        // Buttons
        buttonBg           = Color(0xFF4A5942),
        buttonText         = Color(0xFFDEDFD6),
        buttonPrimaryBg    = Color(0xFF615820),  // --accent-dim
        buttonPrimaryText  = Color(0xFFC4B550),  // --accent
        buttonHover        = Color(0xFF958831),  // --secondary-accent
        buttonActive       = Color(0xFF3E4637),
        buttonDisabledBg   = Color(0xFF4A5942),
        buttonDisabledText = Color(0xFF292C21),  // --disabled-text

        // Bevels — the EXACT values from guh.txt
        bevelHighlight = Color(0xFF8C9284),  // --border-light
        bevelShadow    = Color(0xFF292C21),  // --border-dark
        bevelBorder    = Color(0xFF292C21),  // --border-dark

        // Console
        consoleBg      = Color(0xFF000000),  // .fw-code-block pre
        consoleText    = Color(0xFFD4D4D4),
        consolePrompt  = Color(0xFFDCDCAA),  // .pwsh-cmd
        consoleError   = Color(0xFFE05252),  // --red
        consoleWarning = Color(0xFFE8A838),  // .cfg-auth-warning
        consoleSuccess = Color(0xFF3DBA6B),  // --green
        consoleInfo    = Color(0xFFA0AA95),  // --text-3

        // Accents
        accentMauve    = Color(0xFFA0AA95),  // --text-3
        accentPink     = Color(0xFFC4B550),  // --accent
        accentPeach    = Color(0xFF958831),  // --secondary-accent
        accentYellow   = Color(0xFFC4B550),  // --accent
        accentGreen    = Color(0xFF3DBA6B),  // --green
        accentTeal     = Color(0xFF7F8C7F),  // --slider
        accentSky      = Color(0xFFA0AA95),  // --text-3
        accentLavender = Color(0xFF8C9284)   // --border-light
    )

    // Aurora Field: deep evergreen surfaces with soft mint and aurora-cyan accents.
    val auroraField = ThemeSpec(
        id = "aurora_field",
        displayName = "Aurora Field",
        mode = ThemeMode.DARK,

        fontsPrimary = Color(0xFFD8EEE6),
        fontsSecondary = Color(0xFF9BBDB2),
        fontsHeadings = Color(0xFFF0FFF8),
        fontsLinks = Color(0xFF8FE5C5),
        fontsCode = Color(0xFF9BE9E0),

        bgBase = Color(0xFF102B29),
        bgMantle = Color(0xFF0B211F),
        bgCrust = Color(0xFF071816),
        bgSurface = Color(0xFF193A36),
        bgOverlay = Color(0xFF28534B),

        buttonBg = Color(0xFF28534B),
        buttonText = Color(0xFFD8EEE6),
        buttonPrimaryBg = Color(0xFF8FE5C5),
        buttonPrimaryText = Color(0xFF09211C),
        buttonHover = Color(0xFFB4F2D9),
        buttonActive = Color(0xFF63CFA8),
        buttonDisabledBg = Color(0xFF193A36),
        buttonDisabledText = Color(0xFF66877D),

        bevelHighlight = Color(0xFF47766A),
        bevelShadow = Color(0xFF071816),
        bevelBorder = Color(0xFF28534B),

        consoleBg = Color(0xFF071816),
        consoleText = Color(0xFFD8EEE6),
        consolePrompt = Color(0xFF8FE5C5),
        consoleError = Color(0xFFFF7B82),
        consoleWarning = Color(0xFFEACB83),
        consoleSuccess = Color(0xFF8FE5C5),
        consoleInfo = Color(0xFF9BE9E0),

        accentMauve = Color(0xFFC5B4E8),
        accentPink = Color(0xFFF0AFCB),
        accentPeach = Color(0xFFE7B18D),
        accentYellow = Color(0xFFEAD58D),
        accentGreen = Color(0xFF8FE5C5),
        accentTeal = Color(0xFF70D7C8),
        accentSky = Color(0xFF8BCFE8),
        accentLavender = Color(0xFFB8C5F0)
    )

    // ====================================================================
    // ALPHA FOUNDER — exclusive theme, unlocked only by finding the easter
    // egg. Do not remove from ThemeCatalog.all; the picker filters by
    // unlock state, not by absence.
    // ====================================================================
    val alphaFounder = ThemeSpec(
        id = "alpha_founder",
        displayName = "Alpha Founder",
        mode = ThemeMode.DARK,

        fontsPrimary = Color(0xFFF5E6D3),
        fontsSecondary = Color(0xFFB8A88F),
        fontsHeadings = Color(0xFFFFF5E1),
        fontsLinks = Color(0xFFFFB454),
        fontsCode = Color(0xFFFF8A65),

        bgBase = Color(0xFF14100B),
        bgMantle = Color(0xFF1C1712),
        bgCrust = Color(0xFF0B0805),
        bgSurface = Color(0xFF221B14),
        bgOverlay = Color(0xFF2D241A),

        buttonBg = Color(0xFF2D241A),
        buttonText = Color(0xFFF5E6D3),
        buttonPrimaryBg = Color(0xFFFFB454),
        buttonPrimaryText = Color(0xFF14100B),
        buttonHover = Color(0xFFFFC670),
        buttonActive = Color(0xFFFFD89C),
        buttonDisabledBg = Color(0xFF221B14),
        buttonDisabledText = Color(0xFF6E5F4A),

        bevelHighlight = Color(0xFF3E3020),
        bevelShadow = Color(0xFF0B0805),
        bevelBorder = Color(0xFF3A2E1F),

        consoleBg = Color(0xFF1C1712),
        consoleText = Color(0xFFF5E6D3),
        consolePrompt = Color(0xFFFFB454),
        consoleError = Color(0xFFFF6B6B),
        consoleWarning = Color(0xFFFFD54F),
        consoleSuccess = Color(0xFFB9F18A),
        consoleInfo = Color(0xFFFFB454),

        accentMauve = Color(0xFFD4A5E6),
        accentPink = Color(0xFFFF9EB8),
        accentPeach = Color(0xFFFFAB7B),
        accentYellow = Color(0xFFFFD54F),
        accentGreen = Color(0xFFB9F18A),
        accentTeal = Color(0xFF7BD9B9),
        accentSky = Color(0xFF7FC8E8),
        accentLavender = Color(0xFFC4B5FF)
    )


    private fun paletteTheme(
        base: ThemeSpec,
        id: String,
        name: String,
        bg: Color,
        mantle: Color,
        crust: Color,
        surface: Color,
        overlay: Color,
        text: Color,
        secondary: Color,
        heading: Color,
        accent: Color,
        accentSoft: Color,
        code: Color,
        success: Color,
        warning: Color,
        danger: Color,
        info: Color,
        borderLight: Color,
        borderDark: Color
    ) = base.copy(
        id = id,
        displayName = name,
        fontsPrimary = text,
        fontsSecondary = secondary,
        fontsHeadings = heading,
        fontsLinks = accent,
        fontsCode = code,
        bgBase = bg,
        bgMantle = mantle,
        bgCrust = crust,
        bgSurface = surface,
        bgOverlay = overlay,
        buttonBg = overlay,
        buttonText = text,
        buttonPrimaryBg = accent,
        buttonPrimaryText = if (base.mode == ThemeMode.DAY) Color(0xFFFFFFFF) else crust,
        buttonHover = accentSoft,
        buttonActive = accentSoft,
        buttonDisabledBg = surface,
        buttonDisabledText = secondary.copy(alpha = 0.55f),
        bevelHighlight = borderLight,
        bevelShadow = borderDark,
        bevelBorder = borderLight.copy(alpha = 0.55f),
        consoleBg = mantle,
        consoleText = text,
        consolePrompt = accent,
        consoleError = danger,
        consoleWarning = warning,
        consoleSuccess = success,
        consoleInfo = info,
        accentMauve = accentSoft,
        accentPink = code,
        accentPeach = warning,
        accentYellow = warning,
        accentGreen = success,
        accentTeal = info,
        accentSky = info,
        accentLavender = accentSoft
    )

    // Dark palettes
    val indigoHour = paletteTheme(
        monoDark, "indigo_hour", "Indigo Hour",
        Color(0xFF17172F), Color(0xFF111326), Color(0xFF090B19), Color(0xFF222347), Color(0xFF343866),
        Color(0xFFE3E5FF), Color(0xFFA9AED8), Color(0xFFF7F5FF), Color(0xFFA9A7FF), Color(0xFF7777D8),
        Color(0xFFFF9BCB), Color(0xFF73D6B2), Color(0xFFF2C879), Color(0xFFF27C91), Color(0xFF8ED4F0),
        Color(0xFF555887), Color(0xFF080A17)
    )
    val harborDawn = paletteTheme(
        monoDark, "harbor_dawn", "Harbor Dawn",
        Color(0xFF142B3A), Color(0xFF102331), Color(0xFF091720), Color(0xFF1D3C4D), Color(0xFF31596A),
        Color(0xFFDCEEF4), Color(0xFFA2C1CC), Color(0xFFF1FAFC), Color(0xFF76C8D6), Color(0xFF4A9EAE),
        Color(0xFFFFB58E), Color(0xFF79D4B0), Color(0xFFEBC77E), Color(0xFFE77E83), Color(0xFF9ADCEB),
        Color(0xFF547C89), Color(0xFF07151D)
    )
    val lowTide = paletteTheme(
        monoDark, "low_tide", "Low Tide",
        Color(0xFF102B35), Color(0xFF0B222B), Color(0xFF06161D), Color(0xFF183D49), Color(0xFF285A65),
        Color(0xFFD9F0EF), Color(0xFF9CBFBE), Color(0xFFF2FFFC), Color(0xFF69C7C0), Color(0xFF3C9998),
        Color(0xFFFFC08F), Color(0xFF7BD6AD), Color(0xFFE7C77D), Color(0xFFE87979), Color(0xFF8DD9E3),
        Color(0xFF4B7880), Color(0xFF06171D)
    )
    val kyotoDusk = paletteTheme(
        monoDark, "kyoto_dusk", "Kyoto Dusk",
        Color(0xFF20283D), Color(0xFF192033), Color(0xFF101522), Color(0xFF2C3852), Color(0xFF45536F),
        Color(0xFFE8E6F2), Color(0xFFB8B8CC), Color(0xFFFFF8F0), Color(0xFFE5AD78), Color(0xFFB97D69),
        Color(0xFFD9A6B2), Color(0xFF91C6A7), Color(0xFFE8C77F), Color(0xFFE78383), Color(0xFF91C9D8),
        Color(0xFF65728B), Color(0xFF0D1320)
    )
    val cedarSmoke = paletteTheme(
        monoDark, "cedar_smoke", "Cedar Smoke",
        Color(0xFF292522), Color(0xFF211D1A), Color(0xFF151210), Color(0xFF38312B), Color(0xFF51473D),
        Color(0xFFECE4D9), Color(0xFFC0B2A2), Color(0xFFFFF8EE), Color(0xFFD5A77A), Color(0xFFAA7955),
        Color(0xFFE6B7A1), Color(0xFF9CC69A), Color(0xFFE6C47E), Color(0xFFE17D70), Color(0xFF9FC6C2),
        Color(0xFF75685B), Color(0xFF100D0B)
    )
    val kelpForest = paletteTheme(
        monoDark, "kelp_forest", "Kelp Forest",
        Color(0xFF102B25), Color(0xFF0B211C), Color(0xFF061611), Color(0xFF1A3B31), Color(0xFF2E5847),
        Color(0xFFDCEDE2), Color(0xFFA1C1AC), Color(0xFFF4FFF6), Color(0xFF8CCB91), Color(0xFF579C72),
        Color(0xFFE1B78E), Color(0xFF8CCB91), Color(0xFFE7C77D), Color(0xFFE47D79), Color(0xFF79C8B5),
        Color(0xFF547A65), Color(0xFF06140F)
    )
    val redHorizon = paletteTheme(
        monoDark, "red_horizon", "Red Horizon",
        Color(0xFF301B29), Color(0xFF261521), Color(0xFF160C14), Color(0xFF472433), Color(0xFF663748),
        Color(0xFFF3E0E6), Color(0xFFC9A7B2), Color(0xFFFFF4F4), Color(0xFFFF7185), Color(0xFFC94D65),
        Color(0xFFFFB18D), Color(0xFF91C99B), Color(0xFFEBC47B), Color(0xFFFF7185), Color(0xFF9CCBDD),
        Color(0xFF875466), Color(0xFF130810)
    )
    val shrineGate = paletteTheme(
        monoDark, "shrine_gate", "Shrine Gate",
        Color(0xFF2C1720), Color(0xFF23121A), Color(0xFF140A10), Color(0xFF40212B), Color(0xFF5C303A),
        Color(0xFFF3E7DC), Color(0xFFC9B2A5), Color(0xFFFFF8E9), Color(0xFFE6B85C), Color(0xFFB9873D),
        Color(0xFFD99A9A), Color(0xFF9BC69A), Color(0xFFE6B85C), Color(0xFFE47B79), Color(0xFF8EC7C6),
        Color(0xFF79515A), Color(0xFF12080D)
    )
    val moonHaze = paletteTheme(
        monoDark, "moon_haze", "Moon Haze",
        Color(0xFF252A39), Color(0xFF1C202D), Color(0xFF11151F), Color(0xFF343B4E), Color(0xFF4A5368),
        Color(0xFFE6EAF2), Color(0xFFB4BECE), Color(0xFFF8FAFF), Color(0xFFB3C4E2), Color(0xFF8197BB),
        Color(0xFFE0B5C4), Color(0xFF9DCBB9), Color(0xFFE8CC91), Color(0xFFE7828B), Color(0xFF9DCFE0),
        Color(0xFF68758B), Color(0xFF0D111A)
    )

    // Day palettes
    val fujiMorning = paletteTheme(
        latte, "fuji_morning", "Fuji Morning",
        Color(0xFFF4E8E2), Color(0xFFE9DAD7), Color(0xFFD8C5C6), Color(0xFFFFF7F1), Color(0xFFE4CFD0),
        Color(0xFF51434A), Color(0xFF806D75), Color(0xFF342A31), Color(0xFFB76D85), Color(0xFF94516B),
        Color(0xFF9C617A), Color(0xFF548B6A), Color(0xFFB47A40), Color(0xFFB85A65), Color(0xFF668DA8),
        Color(0xFFC9AEB1), Color(0xFFB7A0A5)
    )
    val persimmonHaze = paletteTheme(
        latte, "persimmon_haze", "Persimmon Haze",
        Color(0xFFF5E5DC), Color(0xFFEAD5C8), Color(0xFFD9BDAE), Color(0xFFFFF7F0), Color(0xFFE9C7B5),
        Color(0xFF573F37), Color(0xFF84675C), Color(0xFF382720), Color(0xFFC75F3D), Color(0xFF9E492F),
        Color(0xFF9B5E4D), Color(0xFF58865C), Color(0xFFB37A36), Color(0xFFB94C45), Color(0xFF668DA8),
        Color(0xFFCBAA98), Color(0xFFB79A8A)
    )
    val snowCountry = paletteTheme(
        latte, "snow_country", "Snow Country",
        Color(0xFFE9EEF2), Color(0xFFDDE5EB), Color(0xFFC9D4DE), Color(0xFFF8FBFD), Color(0xFFD8E1E9),
        Color(0xFF3C4B59), Color(0xFF667988), Color(0xFF263744), Color(0xFF4F86B5), Color(0xFF38658F),
        Color(0xFF8A6D83), Color(0xFF4D8A70), Color(0xFFB08342), Color(0xFFB85B62), Color(0xFF4F86B5),
        Color(0xFFB6C5D0), Color(0xFFA0B1BE)
    )
    val tottoriDunes = paletteTheme(
        latte, "tottori_dunes", "Tottori Dunes",
        Color(0xFFF1E9D7), Color(0xFFE7DCC5), Color(0xFFD6C7A8), Color(0xFFFFF9EA), Color(0xFFE6D6B8),
        Color(0xFF514637), Color(0xFF7B6D58), Color(0xFF342B20), Color(0xFFB78B42), Color(0xFF8E6A2F),
        Color(0xFF9C7159), Color(0xFF66845A), Color(0xFFB78B42), Color(0xFFB85B52), Color(0xFF648A96),
        Color(0xFFC8B99A), Color(0xFFB3A17D)
    )

    // Order = display order in the picker.
    val darkFlavors = listOf(
        frappe, macchiato, mocha, monoDark, vgui, auroraField, alphaFounder,
        indigoHour, harborDawn, lowTide, kyotoDusk, cedarSmoke, kelpForest,
        redHorizon, shrineGate, moonHaze
    )
    val lightFlavors = listOf(latte, monoLight, fujiMorning, persimmonHaze, snowCountry, tottoriDunes)
    val all = lightFlavors + darkFlavors
    val default = monoDark

    fun byId(id: String): ThemeSpec = all.find { it.id == id } ?: default
}

/** Persists theme preferences: Day/Dark mode + selected flavor in each mode. */
object ThemeStore {
    private const val PREFS = "oh_shoot_prefs"
    private const val KEY_MODE = "theme_mode"
    private const val KEY_DARK_FLAVOR = "dark_flavor_id"
    private const val KEY_LIGHT_FLAVOR = "light_flavor_id"

    /**
     * In-memory cache of the selected theme. Eliminates a SharedPreferences
     * read on every widget refresh and every tab composition. Invalidated
     * whenever the mode or flavor is written.
     */
    @Volatile
    private var cached: ThemeSpec? = null

    fun getSelectedTheme(context: Context): ThemeSpec {
        cached?.let { return it }

        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val mode = runCatching {
            ThemeMode.valueOf(
                prefs.getString(KEY_MODE, ThemeMode.DARK.name) ?: ThemeMode.DARK.name
            )
        }.getOrDefault(ThemeMode.DARK)
        val result = if (mode == ThemeMode.DAY) {
            val id = prefs.getString(KEY_LIGHT_FLAVOR, "latte") ?: "latte"
            ThemeCatalog.lightFlavors.find { it.id == id } ?: ThemeCatalog.latte
        } else {
            val id = prefs.getString(KEY_DARK_FLAVOR, ThemeCatalog.default.id)
                ?: ThemeCatalog.default.id
            ThemeCatalog.darkFlavors.find { it.id == id } ?: ThemeCatalog.default
        }
        cached = result
        return result
    }

    fun setMode(context: Context, mode: ThemeMode) {
        cached = null
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_MODE, mode.name)
            .apply()
    }

    fun setDarkFlavor(context: Context, theme: ThemeSpec) {
        cached = null
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_DARK_FLAVOR, theme.id)
            .putString(KEY_MODE, ThemeMode.DARK.name)
            .apply()
    }

    fun setLightFlavor(context: Context, theme: ThemeSpec) {
        cached = null
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_LIGHT_FLAVOR, theme.id)
            .putString(KEY_MODE, ThemeMode.DAY.name)
            .apply()
    }
}