package dev.ensui.halite.licences

import java.io.ByteArrayOutputStream
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class SpdxTest {
    private fun canon(s: String) = Expr.parse(s).toString()

    @Test fun readsWhatPomsAndCratesWrite() {
        assertEquals("MIT OR Apache-2.0", canon("MIT/Apache-2.0"))
        assertEquals("(MIT OR Apache-2.0) AND ISC", canon("(MIT or Apache-2.0) and ISC"))
        assertEquals("MIT OR Apache-2.0 AND ISC", canon("MIT OR Apache-2.0 AND ISC"))
        assertEquals("GPL-2.0-only WITH Classpath-exception-2.0", canon("GPL-2.0-only WITH Classpath-exception-2.0"))
        assertEquals("MIT", canon("((MIT))"))
    }

    @Test fun refusesWhatIsntAnExpression() {
        for (bad in listOf("", "MIT OR", "AND MIT", "(MIT", "MIT)", "MIT Apache-2.0", "MIT WITH", "MIT OR OR ISC")) {
            assertThrows(bad, IllegalArgumentException::class.java) { Expr.parse(bad) }
        }
    }

    @Test fun orderDoesntMatterOnceNormalised() {
        val n = { s: String -> Expr.parse(s).normalised().toString() }
        assertEquals(n("MIT OR Apache-2.0"), n("Apache-2.0 OR MIT"))
        assertEquals("Apache-2.0 OR MIT", n("MIT OR Apache-2.0 OR MIT"))
    }

    @Test fun policyChecksEitherSideOfOrAndBothOfAnd() {
        val p = Policy(listOf("MIT", "Apache-2.0"), mapOf("a:b" to listOf("MPL-2.0")))
        assertTrue(p.allows("x:y", Expr.parse("LGPL-2.1-only OR Apache-2.0")))
        assertFalse(p.allows("x:y", Expr.parse("MIT AND LGPL-2.1-only")))
        assertTrue(p.allows("a:b", Expr.parse("MPL-2.0")))
        assertFalse(p.allows("x:y", Expr.parse("MPL-2.0")))
    }

    @Test fun theDefaultPolicyIsTheRepositorysDenyToml() {
        val deny = File(System.getProperty("halite.denyToml")).readText()
        val allow = Regex("(?m)^allow = \\[(.*)]").find(deny)!!.groupValues[1]
        assertEquals(Regex("\"([^\"]+)\"").findAll(allow).map { it.groupValues[1] }.toList(), Policy.SUITE_ALLOW)
    }
}

class LicenceNamesTest {
    private fun known(name: String?, url: String?) = (LicenceNames.spdxFor(name, url) as LicenceNames.Result.Known).spdx

    @Test fun theWaysPomsNameApache() {
        val apache = "http://www.apache.org/licenses/LICENSE-2.0.txt"
        assertEquals("Apache-2.0", known("The Apache Software License, Version 2.0", apache))
        assertEquals("Apache-2.0", known("Apache-2.0", "https://www.apache.org/licenses/LICENSE-2.0.txt"))
        assertEquals("Apache-2.0", known("Apache License v2.0", null))
        assertEquals("Apache-2.0", known("ASL 2.0", null))
        assertEquals("Apache-2.0", known(null, "https://apache.org/licenses/LICENSE-2.0/"))
    }

    @Test fun otherCommonOnes() {
        assertEquals("MIT", known("The MIT License", "https://opensource.org/licenses/MIT"))
        assertEquals("BSD-3-Clause", known("New BSD License", null))
        assertEquals("BSD-2-Clause", known("Simplified BSD", null))
        assertEquals("EPL-2.0", known("Eclipse Public License - v 2.0", null))
        assertEquals("LGPL-2.1-only", known("LGPL, version 2.1", "http://www.gnu.org/licenses/licenses.html"))
        assertEquals("LGPL-2.1-or-later", known("GNU Lesser General Public License v2.1 or later", null))
        assertEquals("GPL-2.0-only WITH Classpath-exception-2.0", known("GPL2 w/ CPE", null))
        assertEquals("MIT OR Apache-2.0", known("MIT OR Apache-2.0", null))
    }

    @Test fun vagueNamesArentGuessed() {
        for (vague in listOf("BSD", "GPL", "Custom", "Android Software Development Kit License")) {
            assertTrue(vague, LicenceNames.spdxFor(vague, null) is LicenceNames.Result.Unknown)
        }
    }

    @Test fun aNameAndALinkThatDisagreeAreAProblem() {
        val r = LicenceNames.spdxFor("MIT License", "https://www.apache.org/licenses/LICENSE-2.0")
        assertTrue(r is LicenceNames.Result.Unknown)
        assertTrue((r as LicenceNames.Result.Unknown).why.contains("says"))
    }
}

class PomTest {
    private fun pom(body: String) = PomInfo.parse("<project>$body</project>".toByteArray())

    @Test fun readsTheFieldsAndFillsProperties() {
        val p = pom(
            """
            <groupId>g</groupId><artifactId>a</artifactId><version>1.2</version><name>Thing</name>
            <properties><repo>github.com/x/a</repo></properties>
            <url>https://${'$'}{repo}</url>
            <scm><connection>scm:git:https://github.com/x/a.git</connection></scm>
            <licenses><license><name>MIT</name><url>https://opensource.org/licenses/MIT</url></license></licenses>
            <developers><developer><name>Ann</name><email>ann@example.com</email></developer><developer><organization>Acme</organization></developer></developers>
            """,
        )
        assertEquals(Coordinates("g", "a", "1.2"), p.coordinates)
        assertEquals("https://github.com/x/a", p.url)
        assertEquals("https://github.com/x/a.git", p.scm)
        assertEquals(listOf("Ann", "Acme"), p.developers)
        assertEquals("MIT", p.licences.single().name)
    }

    @Test fun anUnknownPropertyIsDropped() {
        assertNull(pom("<groupId>g</groupId><artifactId>a</artifactId><version>1</version><url>https://\${nope}/x</url>").url)
    }

    @Test fun inheritsLicencesFromItsParent() {
        val child = pom("<parent><groupId>g</groupId><artifactId>parent</artifactId><version>7</version></parent><artifactId>a</artifactId>")
        val parent = pom("<groupId>g</groupId><artifactId>parent</artifactId><version>7</version><licenses><license><name>Apache-2.0</name></license></licenses>")
        val merged = child.inheriting(parent)
        assertEquals("g", child.group)
        assertEquals("7", child.version)
        assertEquals("Apache-2.0", merged.licences.single().name)
        assertEquals(Coordinates("g", "parent", "7"), merged.licencesFrom)
    }

    @Test fun refusesDoctypes() {
        val evil = """<?xml version="1.0"?><!DOCTYPE p [<!ENTITY x SYSTEM "file:///etc/passwd">]><project><groupId>&x;</groupId></project>"""
        assertThrows(Exception::class.java) { PomInfo.parse(evil.toByteArray()) }
    }
}

class TextsTest {
    @get:Rule val tmp = TemporaryFolder()

    private fun std(id: String) = Texts.standard(id, "Someone")!!

    private fun zip(entries: Map<String, ByteArray>): ByteArray {
        val bytes = ByteArrayOutputStream()
        ZipOutputStream(bytes).use { z -> entries.forEach { (n, b) -> z.putNextEntry(ZipEntry(n)); z.write(b); z.closeEntry() } }
        return bytes.toByteArray()
    }

    @Test fun findsLicenceFilesInAJarAndInsideAnAar() {
        val jar = zip(mapOf("META-INF/LICENSE" to std("MIT").toByteArray(), "META-INF/NOTICE.txt" to "Copyright Acme".toByteArray(),
            "META-INF/foo.kotlin_module" to byteArrayOf(1), "License.class" to byteArrayOf(1), "a/b/c/d/e/LICENSE" to "deep".toByteArray()))
        val aar = tmp.newFile("x.aar").apply {
            writeBytes(zip(mapOf("classes.jar" to jar, "AndroidManifest.xml" to "<m/>".toByteArray(),
                "META-INF/androidx/camera/camera-core/LICENSE.txt" to std("Apache-2.0").toByteArray())))
        }
        val texts = Texts.inArchive(aar)
        assertEquals(
            listOf("x.aar!/META-INF/androidx/camera/camera-core/LICENSE.txt", "x.aar!/classes.jar!/META-INF/LICENSE", "x.aar!/classes.jar!/META-INF/NOTICE.txt"),
            texts.map { it.file },
        )
    }

    @Test fun recognisesLicencesByTheirWording() {
        for (id in listOf("MIT", "Apache-2.0", "BSD-3-Clause", "ISC", "MPL-2.0", "EPL-2.0", "EPL-1.0", "LGPL-2.1", "GPL-2.0", "CDDL-1.1")) {
            assertTrue("$id: ${Texts.recognise(std(id))}", Texts.baseId(id) in Texts.recognise(std(id)))
        }
        assertEquals(listOf("MIT"), Texts.recognise(std("MIT").lines().joinToString("\n") { "// $it" }))
        assertEquals(emptyList<String>(), Texts.recognise("This product includes software developed at Acme."))
    }

    @Test fun aStandardTextNamesWhoHoldsTheCopyright() {
        assertTrue(std("MIT").contains("Copyright (c) Someone"))
        assertFalse(std("MIT").contains("<year>"))
        assertEquals(Texts.standard("LGPL-2.1", "x"), Texts.standard("LGPL-2.1-or-later", "x"))
    }

    @Test fun theSameTextHasTheSameIdAsInTheRustTool() {
        // The Rust side hashes the same tidied bytes (crates/halite-licences, report::text_id).
        assertEquals("e3b0c44298fc1c149afbf4c8", Report.textId(""))
        assertEquals("a\nb", Texts.tidy("\n\r\na  \r\nb\n\n"))
    }
}

class ReportTest {
    private fun pom(g: String, a: String, licences: List<PomLicence>, scm: String? = null, devs: List<String> = emptyList()) =
        PomInfo(g, a, "1.0", null, null, scm, null, devs, licences, null)

    private val apache = PomLicence("The Apache Software License, Version 2.0", "http://www.apache.org/licenses/LICENSE-2.0.txt")
    private val mit = PomLicence("MIT", null)
    private val policy = Policy(Policy.SUITE_ALLOW)

    @Test fun groupsByProjectAndStoresEachTextOnce() {
        val support = "https://cs.android.com/androidx/platform/frameworks/support"
        val json = Report.build(
            "android",
            listOf(
                Library(pom("androidx.core", "core", listOf(apache), support), emptyList()),
                Library(pom("androidx.lifecycle", "lifecycle-runtime", listOf(apache), support), emptyList()),
                Library(pom("com.x", "solo", listOf(mit), "git@github.com:x/solo.git", listOf("Ann")), emptyList()),
            ),
            policy,
        )
        assertTrue(json, json.contains("\"name\": \"androidx\""))
        assertTrue(json.contains("\"url\": \"https://github.com/x/solo\""))
        assertTrue(json.contains("Copyright (c) Ann"))
        assertEquals("one Apache text for both AndroidX libraries", 1, Regex("TERMS AND CONDITIONS FOR USE").findAll(json).count())
        assertEquals(json, Report.build("android", listOf(
            Library(pom("com.x", "solo", listOf(mit), "git@github.com:x/solo.git", listOf("Ann")), emptyList()),
            Library(pom("androidx.lifecycle", "lifecycle-runtime", listOf(apache), support), emptyList()),
            Library(pom("androidx.core", "core", listOf(apache), support), emptyList()),
        ), policy), )
    }

    @Test fun severalLicencesAllApplyUnlessTheProjectSaysItsAChoice() {
        val libyuv = PomLicence("BSD License", "https://chromium.googlesource.com/libyuv/libyuv/+/refs/heads/main/README.chromium")
        val camera = Report.build("android", listOf(Library(pom("androidx.camera", "camera-core", listOf(apache, libyuv), devs = listOf("The Android Open Source Project")), emptyList())), policy)
        assertTrue(camera, camera.contains("\"licence\": \"Apache-2.0 AND BSD-3-Clause\""))
        assertTrue("the bundled code's own holders", camera.contains("Copyright (c) The LibYuv Project Authors"))
        assertTrue(camera.contains("all of them apply"))

        val lgpl = PomLicence("LGPL, version 2.1", "http://www.gnu.org/licenses/licenses.html")
        val jna = Report.build("android", listOf(Library(pom("net.java.dev.jna", "jna", listOf(lgpl, apache)), emptyList())), policy)
        assertTrue(jna, jna.contains("\"licence\": \"LGPL-2.1-or-later OR Apache-2.0\""))
        assertTrue("both texts shown", jna.contains("GNU LESSER GENERAL PUBLIC LICENSE") && jna.contains("TERMS AND CONDITIONS FOR USE"))

        val e = assertThrows(Report.Problems::class.java) {
            Report.build("android", listOf(Library(pom("x", "dual", listOf(lgpl, apache)), emptyList())), policy)
        }
        assertTrue("read as AND, LGPL isn't allowed", e.all.single().contains("LGPL-2.1-only AND Apache-2.0 isn't allowed"))
    }

    @Test fun theSameLicenceLaidOutDifferentlyIsOneText() {
        val apacheText = Texts.standard("Apache-2.0", "x")!!
        val reflowed = Text(apacheText.lines().joinToString("\n") { "    $it" }, "a.jar!/META-INF/LICENSE")
        val json = Report.build("android", listOf(
            Library(pom("g", "a", listOf(apache), "https://github.com/g/g"), listOf(reflowed)),
            Library(pom("g", "b", listOf(apache), "https://github.com/g/g"), emptyList()),
        ), policy)
        assertEquals(1, Regex("TERMS AND CONDITIONS FOR USE").findAll(json).count())
    }

    @Test fun reportsEveryProblemAndHowToFixIt() {
        val e = assertThrows(Report.Problems::class.java) {
            Report.build(
                "android",
                listOf(
                    Library(pom("a", "none", emptyList()), emptyList()),
                    Library(pom("a", "vague", listOf(PomLicence("BSD", null))), emptyList()),
                    Library(pom("a", "gpl", listOf(PomLicence("GPL-2.0-only", null))), emptyList()),
                ),
                policy,
                overrides = mapOf("a:gone" to "MIT"),
            )
        }
        assertEquals(e.all.joinToString("\n"), 4, e.all.size)
        assertTrue(e.all.any { it.contains("licence(\"a:vague\"") })
        assertTrue(e.all.any { it.startsWith("a:gpl:1.0") && it.contains("isn't allowed") })
        assertTrue(e.all.any { it.startsWith("a:gone") && it.contains("doesn't ship it") })
    }

    @Test fun anOverrideReplacesAVagueLicence() {
        val json = Report.build("android", listOf(Library(pom("a", "vague", listOf(PomLicence("BSD", null))), emptyList())), policy, mapOf("a:vague" to "BSD-3-Clause"))
        assertTrue(json.contains("\"licence\": \"BSD-3-Clause\""))
        assertTrue(json.contains("Licence set in the app's build"))
    }

    @Test fun normalisesRepositoryLinks() {
        for (u in listOf("git@github.com:a/b.git", "scm:git:git://github.com/a/b.git", "https://GitHub.com/a/b/tree/main/x", "http://github.com/a/b/")) {
            assertEquals(u, "https://github.com/a/b", Report.normaliseUrl(u))
        }
    }
}
