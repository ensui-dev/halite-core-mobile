package dev.ensui.halite.ui

import java.io.File
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class IconsTest {
    private val all = listOf(HaliteIcons.ArrowLeft, HaliteIcons.Eye, HaliteIcons.EyeSlash, HaliteIcons.GearSix, HaliteIcons.Lock, HaliteIcons.Plus)

    @Test fun everyIconIsPhosphorsGridAt24dp() {
        for (i in all) {
            assertEquals(i.name, 256f, i.viewportWidth)
            assertEquals(i.name, 24f, i.defaultWidth.value)
            assertTrue(i.name, i.root.size > 0)
        }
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
