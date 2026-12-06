package dev.ensui.halite.licences

/**
 * Which SPDX licence a POM's `<license>` means. POMs name licences freely ("The Apache
 * Software License, Version 2.0", "Apache-2.0", "ASL 2.0") and link them in many ways, so both
 * the name and the URL are read:
 *
 * - a name that already is an SPDX expression of known ids is taken as it is;
 * - otherwise the URL and the name are each looked up; when both are known they must agree;
 * - a vague name with no telling URL ("BSD", "GPL") isn't guessed: it's a problem to resolve
 *   with `licence("group:name", "<SPDX>")` in the build, after reading the project's terms.
 */
object LicenceNames {
    /** SPDX ids the tools know (those with a standard text, and their `-only`/`-or-later` forms). */
    val KNOWN: Set<String> = setOf(
        "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "CDLA-Permissive-2.0",
        "CDDL-1.0", "CDDL-1.1", "EPL-1.0", "EPL-2.0", "GPL-2.0-only", "GPL-2.0-or-later", "ISC",
        "LGPL-2.1-only", "LGPL-2.1-or-later", "MIT", "MPL-2.0", "Unicode-3.0", "Unlicense", "Zlib",
        "LLVM-exception", "Classpath-exception-2.0",
    )

    sealed class Result {
        /** [holder]: who a standard text's copyright line names, when it isn't the library's developers (bundled code). */
        data class Known(val spdx: String, val how: String, val holder: String? = null) : Result()
        data class Unknown(val why: String) : Result()
    }

    fun spdxFor(name: String?, url: String?): Result {
        val n = name?.trim().orEmpty()
        val u = url?.trim().orEmpty()
        runCatching { Expr.parse(n) }.getOrNull()?.let { e ->
            if (e.ids().all { it in KNOWN }) return Result.Known(e.toString(), "its SPDX id")
        }
        bundled(u)?.let { (spdx, holder) -> return Result.Known(spdx, "its link to code it bundles", holder) }
        val byUrl = byUrl(u)
        val byName = byName(n)
        return when {
            byUrl != null && byName != null && byUrl != byName ->
                Result.Unknown("its name \"$n\" says $byName but its link $u says $byUrl")
            byUrl != null -> Result.Known(byUrl, "its link")
            byName != null -> Result.Known(byName, "its name")
            else -> Result.Unknown("\"$n\"${if (u.isEmpty()) "" else " ($u)"} isn't a licence this tool recognises")
        }
    }

    /** `https://www.apache.org/licenses/LICENSE-2.0.txt` → `apache.org/licenses/license-2.0`. */
    internal fun normaliseUrl(url: String): String = url.lowercase()
        .substringBefore('#').substringBefore('?')
        .removePrefix("http://").removePrefix("https://").removePrefix("www.")
        .trimEnd('/')
        .removeSuffix(".txt").removeSuffix(".html").removeSuffix(".htm").removeSuffix(".php").removeSuffix(".md")

    private val URLS: Map<String, String> = mapOf(
        "apache.org/licenses/license-2.0" to "Apache-2.0",
        "opensource.org/licenses/apache-2.0" to "Apache-2.0",
        "opensource.org/license/apache-2-0" to "Apache-2.0",
        "opensource.org/licenses/mit" to "MIT",
        "opensource.org/license/mit" to "MIT",
        "opensource.org/licenses/mit-license" to "MIT",
        "mit-license.org" to "MIT",
        "opensource.org/licenses/bsd-3-clause" to "BSD-3-Clause",
        "opensource.org/license/bsd-3-clause" to "BSD-3-Clause",
        "opensource.org/licenses/bsd-2-clause" to "BSD-2-Clause",
        "opensource.org/license/bsd-2-clause" to "BSD-2-Clause",
        "opensource.org/licenses/isc" to "ISC",
        "opensource.org/licenses/isc-license" to "ISC",
        "opensource.org/licenses/zlib" to "Zlib",
        "zlib.net/zlib_license" to "Zlib",
        "boost.org/license_1_0" to "BSL-1.0",
        "boost.org/users/license" to "BSL-1.0",
        "creativecommons.org/publicdomain/zero/1.0" to "CC0-1.0",
        "creativecommons.org/publicdomain/zero/1.0/legalcode" to "CC0-1.0",
        "unlicense.org" to "Unlicense",
        "mozilla.org/mpl/2.0" to "MPL-2.0",
        "eclipse.org/legal/epl-v10" to "EPL-1.0",
        "eclipse.org/legal/epl-v20" to "EPL-2.0",
        "eclipse.org/legal/epl-2.0" to "EPL-2.0",
        "gnu.org/licenses/old-licenses/lgpl-2.1" to "LGPL-2.1-only",
        "gnu.org/licenses/lgpl-2.1" to "LGPL-2.1-only",
        "gnu.org/licenses/old-licenses/gpl-2.0" to "GPL-2.0-only",
        "openjdk.java.net/legal/gplv2+ce" to "GPL-2.0-only WITH Classpath-exception-2.0",
        "openjdk.org/legal/gplv2+ce" to "GPL-2.0-only WITH Classpath-exception-2.0",
        "opensource.org/licenses/cddl1" to "CDDL-1.0",
        "unicode.org/license" to "Unicode-3.0",
    )

    /**
     * Links to code a library bundles, which POMs list as a second licence with a vague name
     * (androidx.camera:camera-core: "BSD License" → libyuv's README). Prefix → licence and the
     * bundled project's copyright holders.
     */
    private val BUNDLED: Map<String, Pair<String, String>> = mapOf(
        "chromium.googlesource.com/libyuv/libyuv" to ("BSD-3-Clause" to "The LibYuv Project Authors"),
    )

    private fun bundled(url: String): Pair<String, String>? {
        if (url.isEmpty()) return null
        val n = normaliseUrl(url)
        return BUNDLED.entries.firstOrNull { n == it.key || n.startsWith(it.key + "/") }?.value
    }

    private fun byUrl(url: String): String? = if (url.isEmpty()) null else URLS[normaliseUrl(url)]

    /** Lower case, words only: "The Apache Software License, Version 2.0" → "the apache software license version 2 0". */
    /** Letters and digits split too ("GPL2" → "gpl 2", "v2.1" → "v 2 1"). */
    private fun words(s: String) = s.lowercase().replace(Regex("[^a-z0-9+]+"), " ").replace(Regex("(?<=[a-z])(?=[0-9])"), " ").trim()

    private fun byName(name: String): String? {
        val w = words(name)
        if (w.isEmpty()) return null
        val has = { s: String -> Regex("(^| )${Regex.escape(s)}( |$)").containsMatchIn(w) }
        val orLater = has("or later") || has("or any later version") || w.contains("+")
        return when {
            // "Apache License 2.0", "ASL 2.0", "Apache 2", "The Apache Software License, Version 2.0"
            (has("apache") || has("asl")) && (has("2 0") || has("2") || has("v2") || has("version 2")) && !has("1 1") -> "Apache-2.0"
            w == "apache license" || w == "the apache license" -> "Apache-2.0"
            w in setOf("mit", "mit license", "the mit license", "mit licence", "expat", "the mit license mit") -> "MIT"
            has("bsd") && (has("3 clause") || has("new") || has("revised") || has("modified") || has("3")) -> "BSD-3-Clause"
            has("bsd") && (has("2 clause") || has("simplified") || has("freebsd") || has("2")) -> "BSD-2-Clause"
            has("0bsd") || (has("zero clause") && has("bsd")) -> "0BSD"
            w == "isc" || w == "isc license" -> "ISC"
            w == "zlib" || w == "zlib license" || w == "the zlib license" -> "Zlib"
            has("boost software license") -> "BSL-1.0"
            has("cc0") -> "CC0-1.0"
            w == "unlicense" || w == "the unlicense" -> "Unlicense"
            (has("mozilla public license") || has("mpl")) && (has("2 0") || has("2")) -> "MPL-2.0"
            (has("eclipse public license") || has("epl")) && (has("2 0") || has("v2 0") || has("2")) -> "EPL-2.0"
            (has("eclipse public license") || has("epl")) && (has("1 0") || has("v1 0") || has("1")) -> "EPL-1.0"
            (has("lgpl") || has("lesser general public license")) && has("2 1") -> if (orLater) "LGPL-2.1-or-later" else "LGPL-2.1-only"
            (has("gpl") || has("general public license")) && has("2") && (has("classpath") || has("cpe") || has("ce")) ->
                "GPL-2.0-only WITH Classpath-exception-2.0"
            has("cddl") && has("1 1") -> "CDDL-1.1"
            has("cddl") && has("1 0") -> "CDDL-1.0"
            else -> null
        }
    }
}
