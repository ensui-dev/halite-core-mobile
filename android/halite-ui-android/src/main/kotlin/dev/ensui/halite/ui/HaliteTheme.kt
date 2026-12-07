package dev.ensui.halite.ui

import android.app.UiModeManager
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalContext

/** The roles Material 3 has no slot for (success, warning, info, focus, the accent, …). */
val LocalHaliteColors = staticCompositionLocalOf<HaliteColors> { error("No HaliteTheme around this.") }

/** Every type role by its token name, the monospace ones (codes, ids) included. */
val LocalHaliteType = staticCompositionLocalOf<HaliteType> { error("No HaliteTheme around this.") }

private val typography = haliteTypography()
private val type = haliteType()
private val shapes = haliteShapes()

/**
 * The suite's theme for [app]: light or dark from the system unless the app's Appearance setting
 * says otherwise ([dark]; D3: the system by default), high contrast from the person's contrast
 * setting; the type scale (system font, D15) and shapes (D17) from the tokens.
 */
@Composable
fun HaliteTheme(app: HaliteApp, dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val mode = haliteMode(dark, highContrast())
    CompositionLocalProvider(LocalHaliteColors provides haliteColors(app, mode), LocalHaliteType provides type) {
        MaterialTheme(colorScheme = haliteColorScheme(app, mode), typography = typography, shapes = shapes, content = content)
    }
}

/** The theme for these settings. */
fun haliteMode(dark: Boolean, highContrast: Boolean): HaliteMode = when {
    dark && highContrast -> HaliteMode.DARK_HC
    dark -> HaliteMode.DARK
    highContrast -> HaliteMode.LIGHT_HC
    else -> HaliteMode.LIGHT
}

/**
 * Whether the person asked for high contrast: Android 14+ reports a contrast level (-1 to 1).
 * High contrast (1) maps to our high-contrast theme; medium (0.5) stays standard.
 */
@Composable
@ReadOnlyComposable
private fun highContrast(): Boolean {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return false
    val ui = LocalContext.current.getSystemService(UiModeManager::class.java) ?: return false
    return ui.contrast > 0.75f
}

/** Halite's extra roles, inside a [HaliteTheme]. */
object Halite {
    /** Every colour role, those Material 3 has no slot for included. */
    val colors: HaliteColors
        @Composable @ReadOnlyComposable get() = LocalHaliteColors.current

    /** Every type role, the monospace ones included (`Halite.type.codeRow`). */
    val type: HaliteType
        @Composable @ReadOnlyComposable get() = LocalHaliteType.current
}
