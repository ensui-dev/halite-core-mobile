package dev.ensui.halite.ui

import dev.ensui.halite.ui.licences.HaliteLicences
import dev.ensui.halite.ui.licences.paragraphs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class NoticesTest {
    private val rust = """
        {
          "format": 1, "kind": "rust",
          "groups": [
            {"name": "uniffi", "licence": "MPL-2.0", "url": "https://github.com/mozilla/uniffi-rs",
             "packages": [{"name": "uniffi_core", "version": "0.33.0", "licence": "MPL-2.0", "source": "https://crates.io/crates/uniffi_core/0.33.0"}],
             "texts": ["aa"], "notes": ["No MPL-2.0 text in the package: the standard MPL-2.0 text is shown."]},
            {"name": "anyhow", "licence": "MIT OR Apache-2.0", "url": null, "packages": [], "texts": ["bb"], "notes": []}
          ],
          "texts": {"aa": "Mozilla Public License\nVersion 2.0", "bb": "Apache \"quoted\" é\\n"}
        }
    """.trimIndent()

    private val android = """
        {"format": 1, "kind": "android", "groups": [
          {"name": "androidx", "licence": "Apache-2.0", "url": "https://cs.android.com/x", "packages": [], "texts": ["bb"], "notes": []}
        ], "texts": {"bb": "Apache \"quoted\" é\\n"}}
    """.trimIndent()

    @Test fun sectionsComeInTheDesignsOrderWhateverTheFileOrder() {
        val n = HaliteLicences.parse(listOf(android, rust))
        assertEquals(listOf("Rust libraries", "Android libraries"), n.sections.map { it.title })
        assertEquals(listOf("anyhow", "uniffi"), n.sections[0].groups.map { it.name })
    }

    @Test fun textsSharedBetweenFilesAreKeptOnce() {
        val n = HaliteLicences.parse(listOf(rust, android))
        assertEquals(2, n.texts.size)
        val anyhow = n.sections[0].groups[0]
        assertEquals(listOf("Apache \"quoted\" é\\n"), n.textsOf(anyhow))
        assertEquals("uniffi_core", n.sections[0].groups[1].packages.single().name)
        assertEquals(null, anyhow.url)
    }

    @Test fun anotherFormatIsABugNotAnEmptyList() {
        assertThrows(IllegalStateException::class.java) { HaliteLicences.parse(listOf("""{"format": 2, "kind": "rust"}""")) }
    }

    @Test fun anUnknownKindStillShows() {
        val n = HaliteLicences.parse(listOf("""{"format": 1, "kind": "fonts", "groups": [], "texts": {}}"""))
        assertEquals("fonts", n.sections.single().title)
    }

    @Test fun paragraphsSplitAtBlankLinesAndKeepLineBreaks() {
        assertEquals(listOf("Title\nVersion 2.0", "1. Definitions"), paragraphs("Title\nVersion 2.0\n\n   \n1. Definitions\n"))
    }
}
