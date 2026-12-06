package dev.ensui.halite.licences

import java.io.File
import java.io.InputStream
import java.util.zip.ZipInputStream

/** One licence text to show; [file] is where it came from, or null for a standard text. */
data class Text(val body: String, val file: String?)

/**
 * Licence texts: the files a library ships, and SPDX's standard texts for licences it has no
 * file for. The rules match the Rust tool's (crates/halite-licences/src/texts.rs), so the same
 * text gets the same id in both notices files.
 */
object Texts {
    /** Licences whose standard text starts with a copyright line to fill in. */
    private val HAS_COPYRIGHT_LINE = setOf("MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC")

    /** Extensions of files that are code or data, even when named like a licence. */
    private val CODE = setOf(
        "class", "kt", "java", "rs", "toml", "json", "c", "h", "cc", "cpp", "py", "sh", "js", "ts",
        "yml", "yaml", "html", "xml", "properties", "version", "kotlin_module", "pro", "so", "dex", "png",
    )

    /** `LICENSE`, `LICENCE.md`, `NOTICE.txt`, `COPYING`, `META-INF/LICENSE-notice.md`, any case. */
    fun isLicenceName(fileName: String): Boolean {
        val n = fileName.lowercase()
        val stem = listOf("licen", "copying", "notice", "copyright", "unlicense").any { n.startsWith(it) }
        val ext = n.substringAfterLast('.', "")
        return stem && (ext.isEmpty() || ext !in CODE)
    }

    /**
     * The licence files in a JAR or an AAR (and the JARs inside an AAR): anywhere under
     * `META-INF/` (AndroidX keeps them at `META-INF/androidx/<group>/<name>/LICENSE.txt`, and
     * bundled code at `META-INF/licenses/…`), elsewhere up to three folders deep. Sorted by path.
     */
    fun inArchive(file: File): List<Text> =
        if (!file.isFile) emptyList() else file.inputStream().use { scan(it, file.name) }.sortedBy { it.file }

    private fun scan(input: InputStream, label: String, depth: Int = 0): List<Text> {
        val out = mutableListOf<Text>()
        val zip = ZipInputStream(input)
        while (true) {
            val e = zip.nextEntry ?: break
            if (e.isDirectory) continue
            val path = e.name.trimStart('/')
            val name = path.substringAfterLast('/')
            when {
                depth == 0 && (path == "classes.jar" || (path.startsWith("libs/") && path.endsWith(".jar"))) ->
                    out += scan(NonClosing(zip), "$label!/$path", depth + 1)
                (path.startsWith("META-INF/") || path.count { it == '/' } <= 3) && isLicenceName(name) -> {
                    val body = tidy(zip.readBytes().toString(Charsets.UTF_8))
                    if (body.isNotEmpty()) out += Text(body, "$label!/$path")
                }
            }
        }
        return out
    }

    /** Lets a nested archive be read without closing the outer one. */
    private class NonClosing(private val inner: InputStream) : InputStream() {
        override fun read() = inner.read()
        override fun read(b: ByteArray, off: Int, len: Int) = inner.read(b, off, len)
        override fun close() {}
    }

    /** `\n` line ends, no trailing spaces, no blank lines at either end. */
    fun tidy(s: String): String {
        val lines = s.replace("\r\n", "\n").replace('\r', '\n').split('\n').map { it.trimEnd() }
        val end = lines.indexOfLast { it.isNotEmpty() } + 1
        val start = lines.indexOfFirst { it.isNotEmpty() }.let { if (it < 0) end else it }
        return lines.subList(start, end).joinToString("\n")
    }

    /** Which licences a text is, by its wording (none for a NOTICE or a list of authors). */
    fun recognise(text: String): List<String> {
        val uncommented = text.lines().joinToString(" ") { it.trimStart().trimStart('/', '*', '#', ';', '-', '!').trim() }
        val t = uncommented.split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ").lowercase()
        val has = { s: String -> t.contains(s) }
        val out = mutableListOf<String>()
        if (has("permission is hereby granted, free of charge, to any person obtaining a copy")) out += "MIT"
        if (has("apache license") && has("version 2.0") &&
            (has("terms and conditions for use, reproduction, and distribution") || has("licensed under the apache license"))) out += "Apache-2.0"
        if (has("llvm exceptions to the apache 2.0 license")) out += "LLVM-exception"
        if (has("redistribution and use in source and binary forms")) {
            out += if (has("neither the name") || has("may be used to endorse or promote")) "BSD-3-Clause" else "BSD-2-Clause"
        }
        if (has("permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted")) {
            out += if (has("provided that the above copyright notice and this permission notice appear in all copies")) "ISC" else "0BSD"
        }
        if (has("this software is provided 'as-is'") && has("altered source versions must be plainly marked")) out += "Zlib"
        if (has("this is free and unencumbered software released into the public domain")) out += "Unlicense"
        if (has("mozilla public license version 2.0") || has("mozilla public license, version 2.0") || has("mozilla public license, v. 2.0")) out += "MPL-2.0"
        if (has("unicode license v3")) { out -= "MIT"; out += "Unicode-3.0" }
        if (has("boost software license - version 1.0")) out += "BSL-1.0"
        if (has("cc0 1.0 universal")) out += "CC0-1.0"
        if (has("community data license agreement - permissive - version 2.0")) out += "CDLA-Permissive-2.0"
        // Java-world licences the Rust side doesn't meet.
        if (has("gnu lesser general public license") && has("version 2.1")) out += "LGPL-2.1"
        if (has("gnu general public license") && has("version 2, june 1991")) out += "GPL-2.0"
        if (has("linking this library statically or dynamically with other modules is making a combined work")) out += "Classpath-exception-2.0"
        if (has("eclipse public license - v 2.0") || has("eclipse public license v2.0")) out += "EPL-2.0"
        if (has("eclipse public license - v 1.0") || has("eclipse public license v1.0")) out += "EPL-1.0"
        if (has("common development and distribution license (cddl) version 1.1")) out += "CDDL-1.1"
        else if (has("common development and distribution license (cddl) version 1.0")) out += "CDDL-1.0"
        return out
    }

    /** `LGPL-2.1-only`, `LGPL-2.1-or-later` and `GPL-2.0+` share their base licence's text. */
    fun baseId(id: String): String = id.removeSuffix("-only").removeSuffix("-or-later").removeSuffix("+")

    /** The standard text for [id], its copyright line naming [who]; null if there's none. */
    fun standard(id: String, who: String): String? {
        val base = baseId(id)
        val body = Texts::class.java.getResourceAsStream("texts/$base.txt")?.use { tidy(it.readBytes().toString(Charsets.UTF_8)) }
            ?: return null
        if (base !in HAS_COPYRIGHT_LINE) return body
        return body.lines().joinToString("\n") { l ->
            if (l.trimStart().startsWith("Copyright") && l.contains('<')) "Copyright (c) $who" else l
        }
    }

    /** What a library's texts came to. */
    data class Found(val texts: List<Text>, val notes: List<String>, val problems: List<String>)

    /**
     * The texts for one library: its archive's licence files first, then a standard text for
     * each licence in [licence] that none of them is.
     */
    fun forLibrary(label: String, files: List<Text>, licence: Expr, who: (String) -> String): Found {
        val texts = files.toMutableList()
        val notes = mutableListOf<String>()
        val problems = mutableListOf<String>()
        val covered = files.flatMap { recognise(it.body) }.map(::baseId).toSet()
        for (id in licence.ids()) {
            if (baseId(id) in covered) continue
            val body = standard(id, who(id))
            if (body == null) {
                problems += "$label: its licence names $id, but the library has no $id text and there's no standard text for it"
            } else {
                notes += "No $id text in the library: the standard $id text is shown."
                texts += Text(body, null)
            }
        }
        return Found(texts, notes, problems)
    }
}
