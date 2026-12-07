package sh.halite.ui

import java.io.File
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class IconsTest {
    private val all = listOf(HaliteIcons.ArrowLeft, HaliteIcons.Eye, HaliteIcons.EyeSlash, HaliteIcons.GearSix, HaliteIcons.Lock, HaliteIcons.Plus, HaliteIcons.PencilSimple, HaliteIcons.MagnifyingGlass, HaliteIcons.DotsThreeVertical)

    @Test fun everyIconIsPhosphorsGridAt24dp() {
        for (i in all) {
            assertEquals(i.name, 256f, i.viewportWidth)
            assertEquals(i.name, 24f, i.defaultWidth.value)
            assertTrue(i.name, i.root.size > 0)
        }
    }

    @Test fun theStatusSetComesInBothWeightsAndOfflineInBold() {
        val status = listOf(
            HaliteIcons.CheckCircle, HaliteIcons.CheckCircleFill, HaliteIcons.XDiamond, HaliteIcons.XDiamondFill,
            HaliteIcons.Question, HaliteIcons.QuestionFill, HaliteIcons.Warning, HaliteIcons.WarningFill,
            HaliteIcons.Clock, HaliteIcons.ClockFill, HaliteIcons.CircleHalf, HaliteIcons.CircleHalfFill,
            HaliteIcons.MinusSquare, HaliteIcons.MinusSquareFill, HaliteIcons.Circle, HaliteIcons.CircleFill,
            HaliteIcons.CircleBold, HaliteIcons.Info, HaliteIcons.InfoFill,
        )
        assertEquals(19, status.map { it.name }.distinct().size)
    }

    @Test fun xDiamondsFillKnocksTheCrossOut() {
        val path = HaliteIcons.XDiamondFill.root.first() as androidx.compose.ui.graphics.vector.VectorPath
        assertEquals(androidx.compose.ui.graphics.PathFillType.EvenOdd, path.pathFillType)
        val svg = File("../../design/icons/halite/regular/x-diamond.svg").readText()
        assertTrue("x-circle's own cross, unscaled", svg.contains("L128,116.69") && svg.contains("A8,8,0,0,1,"))
    }

    @Test fun onlyBackIsMirroredRightToLeft() {
        assertTrue(HaliteIcons.ArrowLeft.autoMirror)
        assertFalse(HaliteIcons.Lock.autoMirror)
    }

    @Test fun theIconNoticeCarriesPhosphorsLicenceUnderItsHash() {
        val json = File("src/main/assets/halite/licences-icons.json").readText()
        // Tidied as every notices generator does: \n line ends, no trailing spaces, no blank ends.
        val licence = File("../../design/icons/phosphor/LICENSE").readText().replace("\r\n", "\n")
            .lines().joinToString("\n") { it.trimEnd() }.trim('\n')
        assertTrue(json.contains("\"kind\": \"icons\""))
        val id = MessageDigest.getInstance("SHA-256").digest(licence.toByteArray()).take(12).joinToString("") { "%02x".format(it) }
        assertTrue("text id $id", json.contains("\"$id\""))
        assertTrue(json.contains("Copyright (c) 2023 Phosphor Icons"))
    }
}
