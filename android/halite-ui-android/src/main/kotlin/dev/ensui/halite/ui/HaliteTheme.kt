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

/** The suite's theme for [app]: light or dark from the system, high contrast from the person's contrast setting. */
@Composable
fun HaliteTheme(app: HaliteApp, content: @Composable () -> Unit) {
    val mode = haliteMode(isSystemInDarkTheme(), highContrast())
    CompositionLocalProvider(LocalHaliteColors provides haliteColors(app, mode)) {
        MaterialTheme(colorScheme = haliteColorScheme(app, mode), content = content)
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

/** Halite's extra colour roles, inside a [HaliteTheme]. */
object Halite {
    val colors: HaliteColors
        @Composable @ReadOnlyComposable get() = LocalHaliteColors.current
}
