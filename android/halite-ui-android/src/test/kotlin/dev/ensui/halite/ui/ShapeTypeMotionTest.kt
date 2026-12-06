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

    @Test fun codesUseTheDefaultFontSemiboldWithTabularFigures() {
        // Owner, W-S8-4 item 1 (design DS29): monospace only for output and long copyable strings.
        for (style in listOf(type.codeDisplay, type.codeRow)) {
            assertEquals(FontFamily.SansSerif, style.fontFamily)
            assertEquals(FontWeight(600), style.fontWeight)
            assertEquals("tnum", style.fontFeatureSettings)
        }
        assertEquals(FontFamily.Monospace, type.mono.fontFamily)
        assertEquals("tnum", type.mono.fontFeatureSettings)
        assertEquals("a code in a row is titleLarge-sized", m3.titleLarge.fontSize, type.codeRow.fontSize)
        assertEquals(m3.displaySmall.fontSize, type.codeDisplay.fontSize)
    }

    @Test fun theCodeRolesDontChangeTheirSlots() {
        val typography = haliteTypography()
        assertEquals("titleLarge stays the section title, not the code", FontWeight(400), typography.titleLarge.fontWeight)
        assertEquals(null, typography.titleLarge.fontFeatureSettings)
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

    @Test fun theHighlightIsATwoSecondDeceleratingFade() {
        val h = HaliteMotion.highlight
        assertEquals("pattern 14: noticed, then gone", 2000, h.durationMs)
        assertEquals(listOf(0f, 0f, 0f, 1f), listOf(h.x1, h.y1, h.x2, h.y2))
        assertEquals("starts fast", 0f, h.easing.transform(0f), 0.001f)
        assertTrue("decelerates: most of the change happens early", h.easing.transform(0.25f) > 0.5f)
        assertEquals(1f, h.easing.transform(1f), 0.001f)
    }
}
