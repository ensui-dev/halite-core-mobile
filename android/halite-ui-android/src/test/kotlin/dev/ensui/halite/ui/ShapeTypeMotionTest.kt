package dev.ensui.halite.ui

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Typography
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The type scale, shapes and springs come from the tokens (D15, D17, D18). */
class ShapeTypeMotionTest {
    private val m3 = Typography()
    private val type = haliteType()

    @Test fun phonesUseMaterialSizesInTheSystemFont() {
        assertEquals(m3.headlineSmall.fontSize, type.titlePage.fontSize)
        assertEquals(m3.bodyLarge.fontSize, type.body.fontSize)
        assertEquals("the system font, not a bundled one", FontFamily.SansSerif, type.body.fontFamily)
        assertEquals(FontWeight(500), type.titleRow.fontWeight)
    }

    @Test fun codesAreMonospacedWithTabularDigits() {
        for (style in listOf(type.mono, type.codeDisplay, type.codeRow)) {
            assertEquals(FontFamily.Monospace, style.fontFamily)
            assertEquals("tnum", style.fontFeatureSettings)
        }
        assertEquals("a code in a row is titleLarge-sized", m3.titleLarge.fontSize, type.codeRow.fontSize)
        assertEquals(m3.displaySmall.fontSize, type.codeDisplay.fontSize)
    }

    @Test fun theMonospaceRolesDontChangeTheirSlots() {
        val typography = haliteTypography()
        assertEquals("titleLarge stays the section title, not the code", FontFamily.SansSerif, typography.titleLarge.fontFamily)
        assertEquals(FontFamily.SansSerif, typography.bodyMedium.fontFamily)
        assertTrue(FILLED_TYPE_SLOTS.containsAll(listOf("titleLarge", "bodyMedium", "labelLarge")))
    }

    @Test fun shapesFollowTheRadii() {
        val shapes = haliteShapes()
        assertEquals(RoundedCornerShape(HaliteRadius.control), shapes.small)
        assertEquals(RoundedCornerShape(12.dp), shapes.medium)
        assertEquals(RoundedCornerShape(28.dp), shapes.extraLarge)
    }

    @Test fun springsAreCriticallyDampedOrSlightlyUnder() {
        val all = listOf(HaliteMotion.feedback, HaliteMotion.state, HaliteMotion.enter, HaliteMotion.exit, HaliteMotion.layout, HaliteMotion.celebrate)
        assertTrue(all.all { it.dampingRatio in 0.8f..1.0f })
        assertTrue("feedback is the quickest", all.all { it.stiffness <= HaliteMotion.feedback.stiffness })
        assertEquals(100, HaliteMotion.REDUCED_MS)
    }
}
