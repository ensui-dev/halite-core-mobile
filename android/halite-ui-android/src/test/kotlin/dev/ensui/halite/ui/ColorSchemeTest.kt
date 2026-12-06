package dev.ensui.halite.ui

import androidx.compose.material3.ColorScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Every Material 3 slot comes from the tokens; none keeps the baseline (tokens-mapping). */
class ColorSchemeTest {
    /** Every colour slot's packed value (Color is a value class: its getters return the raw Long). */
    private fun slots(scheme: ColorScheme): Map<String, Long> =
        ColorScheme::class.java.methods
            .filter { it.name.startsWith("get") && it.parameterCount == 0 && it.returnType == Long::class.javaPrimitiveType }
            .associate { it.name.removePrefix("get").substringBefore('-') to it.invoke(scheme) as Long }

    @Test fun everySlotIsFilledFromTheTokens() {
        // Compared by name: a token can equal Material's baseline by chance (white is white).
        val all = slots(lightColorScheme()).keys.map { it.replaceFirstChar(Char::lowercase) }.toSet()
        assertTrue("found the slots", all.size >= 45)
        assertEquals("slots the generator doesn't fill", emptySet<String>(), all - FILLED_SLOTS)
    }

    @Test fun schemesDifferFromTheBaselineAlmostEverywhere() {
        val baselines = mapOf(false to slots(lightColorScheme()), true to slots(darkColorScheme()))
        for (app in HaliteApp.entries) for (mode in HaliteMode.entries) {
            val same = slots(haliteColorScheme(app, mode)).count { (name, v) -> baselines.getValue(mode.dark)[name] == v }
            assertTrue("$app $mode: $same slots equal the baseline (a scheme not applied?)", same <= 3)
        }
    }

    @Test fun primaryIsTheActionInkAndTheAccentIsTheApps() {
        val vault = haliteColorScheme(HaliteApp.VAULT, HaliteMode.LIGHT)
        val deploy = haliteColorScheme(HaliteApp.DEPLOY, HaliteMode.LIGHT)
        assertEquals(Color(0xFF173142), vault.primary)
        assertEquals("one action ink for every app", vault.primary, deploy.primary)
        assertNotEquals("each app has its own accent", vault.secondary, deploy.secondary)
        assertEquals(Color(0xFFC4DFF3), haliteColorScheme(HaliteApp.VAULT, HaliteMode.DARK).primary)
    }

    @Test fun fleetUsesDeploysTeal() {
        // D33: a recorded exception to D1's accent per app.
        for (mode in HaliteMode.entries) {
            assertEquals("$mode", haliteColors(HaliteApp.DEPLOY, mode).accent, haliteColors(HaliteApp.FLEET, mode).accent)
        }
    }

    @Test fun modes() {
        assertEquals(HaliteMode.DARK_HC, haliteMode(dark = true, highContrast = true))
        assertEquals(HaliteMode.LIGHT, haliteMode(dark = false, highContrast = false))
    }
}
