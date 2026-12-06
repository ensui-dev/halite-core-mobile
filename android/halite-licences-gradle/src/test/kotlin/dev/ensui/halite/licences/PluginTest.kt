package dev.ensui.halite.licences

import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.gradle.testkit.runner.GradleRunner
import org.gradle.testkit.runner.TaskOutcome
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The plugin in a real build, against a local Maven repository, with the configuration cache on. */
class PluginTest {
    @get:Rule val tmp = TemporaryFolder()

    private fun publish(repo: File, g: String, a: String, v: String, pom: String, jarEntries: Map<String, String>? = emptyMap()) {
        val dir = repo.resolve("${g.replace('.', '/')}/$a/$v").apply { mkdirs() }
        dir.resolve("$a-$v.pom").writeText(
            """<?xml version="1.0"?><project><modelVersion>4.0.0</modelVersion>$pom</project>""",
        )
        if (jarEntries != null) {
            ZipOutputStream(dir.resolve("$a-$v.jar").outputStream()).use { z ->
                (jarEntries + ("x/A.class" to "x")).forEach { (n, b) -> z.putNextEntry(ZipEntry(n)); z.write(b.toByteArray()); z.closeEntry() }
            }
        }
    }

    private fun project(deps: List<String>, extra: String = ""): File {
        val repo = tmp.newFolder("repo")
        val apache = "<licenses><license><name>The Apache Software License, Version 2.0</name><url>http://www.apache.org/licenses/LICENSE-2.0.txt</url></license></licenses>"
        // A parent that holds the licence, as Guava's does.
        publish(repo, "com.p", "parent", "3", "<groupId>com.p</groupId><artifactId>parent</artifactId><version>3</version><packaging>pom</packaging>$apache<scm><url>https://github.com/p/p</url></scm>", null)
        publish(repo, "com.p", "child", "1.0", "<parent><groupId>com.p</groupId><artifactId>parent</artifactId><version>3</version></parent><artifactId>child</artifactId><version>1.0</version>" +
            "<dependencies><dependency><groupId>com.m</groupId><artifactId>mit</artifactId><version>2.0</version></dependency></dependencies>")
        publish(repo, "com.m", "mit", "2.0", "<groupId>com.m</groupId><artifactId>mit</artifactId><version>2.0</version><licenses><license><name>MIT</name></license></licenses>",
            mapOf("META-INF/LICENSE" to "MIT License\n\nCopyright (c) 2024 Mit Maker\n\nPermission is hereby granted, free of charge, to any person obtaining a copy of this software"))
        publish(repo, "com.v", "vague", "1.0", "<groupId>com.v</groupId><artifactId>vague</artifactId><version>1.0</version><licenses><license><name>BSD</name></license></licenses>")
        publish(repo, "dev.ensui.halite", "ours", "1.0", "<groupId>dev.ensui.halite</groupId><artifactId>ours</artifactId><version>1.0</version>")
        val dir = tmp.newFolder("app")
        dir.resolve("settings.gradle.kts").writeText("rootProject.name = \"app\"")
        dir.resolve("build.gradle.kts").writeText(
            """
            plugins { java; id("dev.ensui.halite.licences") }
            repositories { maven { url = uri("${repo.toURI()}") } }
            dependencies {
                ${deps.joinToString("\n") { "implementation(\"$it\")" }}
                testImplementation("com.v:vague:1.0")
            }
            $extra
            """.trimIndent(),
        )
        return dir
    }

    private fun runner(dir: File, vararg args: String) =
        GradleRunner.create().withProjectDir(dir).withPluginClasspath().withArguments(*args, "--configuration-cache", "--stacktrace")

    @Test fun writesTheNoticesForWhatShipsAndReusesTheConfigurationCache() {
        val dir = project(listOf("com.p:child:1.0", "dev.ensui.halite:ours:1.0"))
        val first = runner(dir, "haliteLicences").build()
        assertEquals(TaskOutcome.SUCCESS, first.task(":haliteLicences")!!.outcome)
        val json = dir.resolve("build/generated/haliteLicences/halite/licences-jvm.json").readText()
        assertTrue(json, json.contains("\"name\": \"com.p:child\""))
        assertTrue("the licence from the parent POM", json.contains("Licence from the parent POM com.p:parent:3."))
        assertTrue("the transitive MIT library, with its own file", json.contains("Copyright (c) 2024 Mit Maker"))
        assertTrue("ours left out", !json.contains("dev.ensui.halite:ours"))
        assertTrue("test-only left out", !json.contains("com.v:vague"))
        val second = runner(dir, "haliteLicences").build()
        assertTrue(second.output, second.output.contains("Reusing configuration cache") || second.output.contains("Configuration cache entry reused"))
        assertEquals(TaskOutcome.UP_TO_DATE, second.task(":haliteLicences")!!.outcome)
    }

    @Test fun anAppCantReplaceTheSuitesPolicy() {
        val dir = project(listOf("com.m:mit:2.0"), "haliteLicences { allow.set(listOf(\"GPL-3.0-only\")) }")
        val out = runner(dir, "haliteLicences").buildAndFail().output
        assertTrue(out, out.contains("Unresolved reference") && out.contains("allow"))
    }

    @Test fun aVagueLicenceStopsTheBuildUntilTheAppSetsIt() {
        val failing = project(listOf("com.v:vague:1.0"))
        val out = runner(failing, "haliteLicences").buildAndFail().output
        assertTrue(out, out.contains("com.v:vague:1.0: \"BSD\" isn't a licence this tool recognises"))
        assertTrue(out.contains("licence(\"com.v:vague\", \"<SPDX id>\")"))

        tmp.root.listFiles()!!.forEach { it.deleteRecursively() }
        val fixed = project(listOf("com.v:vague:1.0"), "haliteLicences { licence(\"com.v:vague\", \"BSD-3-Clause\") }")
        runner(fixed, "haliteLicences").build()
        assertTrue(fixed.resolve("build/generated/haliteLicences/halite/licences-jvm.json").readText().contains("\"licence\": \"BSD-3-Clause\""))
    }
}
