package dev.ensui.halite.licences

import java.security.MessageDigest

/** One library to account for: its POM (parents applied) and the licence files in its archives. */
data class Library(val pom: PomInfo, val files: List<Text>)

/**
 * The notices file, format 1 (the Rust tool's format; see crates/halite-licences/src/report.rs):
 * libraries grouped by project, each licence text stored once under the first 12 bytes of its
 * SHA-256 in hex. The same inputs give the same bytes.
 */
object Report {
    class Problems(val all: List<String>) : Exception(all.joinToString("\n"))

    private data class Checked(val lib: Library, val licence: Expr, val texts: List<String>, val notes: List<String>)

    /** A POM's licences, read: the expression, holders for bundled code, notes. */
    private class Read(val expr: Expr, val holders: Map<String, String>, val notes: List<String>)

    /**
     * Libraries whose POM lists several licences that are a choice, not all at once (the
     * default reading). Each from the project's own statement.
     */
    val DUAL_LICENSED: Map<String, String> = mapOf(
        // JNA's README: "dual-licensed under 2 alternative Open Source/Free licenses: LGPL 2.1 or later and Apache License 2.0".
        "net.java.dev.jna:jna" to "LGPL-2.1-or-later OR Apache-2.0",
        "net.java.dev.jna:jna-platform" to "LGPL-2.1-or-later OR Apache-2.0",
    )

    /**
     * Checks every library and builds the report.
     *
     * @param overrides `group:name` → SPDX expression, for a POM that names no licence or names
     *   it vaguely. Replaces what the POM says.
     * @throws Problems listing every problem found, not only the first.
     */
    fun build(kind: String, libraries: List<Library>, policy: Policy, overrides: Map<String, String> = emptyMap()): String {
        val problems = mutableListOf<String>()
        val store = sortedMapOf<String, String>()
        // The same licence laid out differently (line breaks, indents) is one text, kept as first met.
        val byWording = mutableMapOf<String, String>()
        val checked = mutableListOf<Checked>()
        for (lib in libraries.sortedBy { it.pom.coordinates.toString() }) {
            val c = lib.pom.coordinates
            val read = licenceOf(lib.pom, overrides[c.module], problems) ?: continue
            val licence = read.expr
            if (!policy.allows(c.module, licence)) problems += "$c: $licence isn't allowed by the licence policy"
            val developers = who(lib.pom)
            val found = Texts.forLibrary(c.toString(), lib.files, licence) { id -> read.holders[id] ?: developers }
            problems += found.problems
            val ids = found.texts.map { t ->
                byWording.getOrPut(t.body.split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")) {
                    textId(t.body).also { store.putIfAbsent(it, t.body) }
                }
            }.distinct()
            val notes = (read.notes + found.notes).toMutableList()
            lib.pom.licencesFrom?.let { notes.add(0, "Licence from the parent POM $it.") }
            checked += Checked(lib, licence, ids, notes)
        }
        for (module in overrides.keys - libraries.map { it.pom.coordinates.module }.toSet()) {
            problems += "$module: a licence is set for it in the build, but the app doesn't ship it (remove the override)"
        }
        if (problems.isNotEmpty()) throw Problems(problems)

        // By project; projects that come out with the same name are one group (AndroidX links
        // both its code search and its GitHub mirror), under the link most of them give.
        val byKey = checked.groupBy { groupKey(it.lib.pom) }
        val groups = byKey.entries.groupBy { (key, members) -> name(key, members) }
            .map { (name, entries) ->
                val key = entries.sortedWith(compareByDescending<Map.Entry<String, List<Checked>>> { it.value.size }.thenBy { it.key }).first().key
                group(name, key, entries.flatMap { it.value })
            }
            .sortedBy { (it["name"] as String).lowercase() }
        return Json.write(sortedMapOf("format" to 1, "kind" to kind, "groups" to groups, "texts" to store)) + "\n"
    }

    /**
     * The POM's licences as one expression. Maven doesn't say whether several `<license>`
     * entries are a choice or all apply, and both happen: JNA is LGPL or Apache, while
     * camera-core is Apache and bundles BSD code. So they're read as all applying (AND), the
     * reading that can't understate what's owed; [DUAL_LICENSED] and the app's own
     * `licence(...)` say where it's a choice. Every text is shown either way.
     */
    private fun licenceOf(pom: PomInfo, override: String?, problems: MutableList<String>): Read? {
        val c = pom.coordinates
        if (override != null) {
            val e = runCatching { Expr.parse(override) }.getOrElse { problems += "$c: the licence set in the build, ${it.message}"; return null }
            return Read(e, emptyMap(), listOf("Licence set in the app's build."))
        }
        DUAL_LICENSED[c.module]?.let { return Read(Expr.parse(it), emptyMap(), listOf("A choice of licences, as the project states.")) }
        if (pom.licences.isEmpty()) {
            problems += "$c: its POM (and its parents') names no licence. Read the project's terms and set it: licence(\"${c.module}\", \"<SPDX id>\")"
            return null
        }
        val holders = mutableMapOf<String, String>()
        val parts = pom.licences.map { l ->
            when (val r = LicenceNames.spdxFor(l.name, l.url)) {
                is LicenceNames.Result.Known -> Expr.parse(r.spdx).also { e -> r.holder?.let { h -> e.ids().forEach { holders[it] = h } } }
                is LicenceNames.Result.Unknown -> {
                    problems += "$c: ${r.why}. Read the project's terms and set it: licence(\"${c.module}\", \"<SPDX id>\")"
                    return null
                }
            }
        }.distinct()
        val notes = if (parts.size > 1) listOf("Its POM lists several licences: all of them apply.") else emptyList()
        return Read(parts.reduce { a, b -> Expr.And(a, b) }, holders, notes)
    }

    /** Who a standard text's copyright line names: the POM's developers, its organisation, or "the X developers". */
    internal fun who(pom: PomInfo): String = when {
        pom.developers.isNotEmpty() -> pom.developers.joinToString(", ")
        pom.organisation != null -> pom.organisation
        else -> "the ${pom.displayName ?: pom.coordinates.module} developers"
    }

    fun textId(body: String): String =
        MessageDigest.getInstance("SHA-256").digest(body.toByteArray(Charsets.UTF_8)).take(12).joinToString("") { "%02x".format(it) }

    /** The project a library belongs to: its source repository, else its website, else its group. */
    private fun groupKey(pom: PomInfo): String =
        (pom.scm ?: pom.url)?.let(::normaliseUrl) ?: "group:${pom.group}"

    /** `git@github.com:a/b.git`, `https://GitHub.com/a/b/tree/main/x` → `https://github.com/a/b`. */
    internal fun normaliseUrl(url: String): String {
        var u = url.trim().removePrefix("scm:").removePrefix("git:").trimEnd('/').removeSuffix(".git")
        Regex("^git@([^:]+):(.+)$").find(u)?.let { u = "https://${it.groupValues[1]}/${it.groupValues[2]}" }
        u = u.replace(Regex("^(git|ssh|http)://"), "https://").replace(Regex("^https://[^@/]+@"), "https://")
        if (!u.startsWith("https://")) return u
        val rest = u.removePrefix("https://")
        val host = rest.substringBefore('/').lowercase()
        val path = rest.substringAfter('/', "").split('/').filter { it.isNotEmpty() }
        val keep = if (host == "github.com" || host == "gitlab.com") path.take(2) else path
        return "https://$host/${keep.joinToString("/")}".trimEnd('/')
    }

    /** One library: its POM's name. Several: their shared Maven group, else its common start, else the repository. */
    private fun name(key: String, members: List<Checked>): String {
        val poms = members.map { it.lib.pom }
        val groupIds = poms.map { it.group }.distinct()
        return when {
            poms.size == 1 -> poms[0].displayName ?: poms[0].coordinates.module
            groupIds.size == 1 -> groupIds[0]
            else -> commonPrefix(groupIds) ?: key.removePrefix("https://").substringAfter('/').ifEmpty { key }
        }
    }

    private fun group(name: String, key: String, members: List<Checked>): Map<String, Any?> {
        val sorted = members.sortedBy { it.lib.pom.coordinates.toString() }
        val licences = sorted.map { it.licence }.distinctBy { it.normalised().toString() }.map { it.toString() }.sorted()
        val textIds = sorted.flatMap { it.texts }.distinct()
        val byNote = linkedMapOf<String, MutableList<String>>()
        for (m in sorted) for (n in m.notes) byNote.getOrPut(n) { mutableListOf() } += m.lib.pom.coordinates.module
        val notes = byNote.map { (note, mods) ->
            val distinct = mods.distinct()
            when {
                distinct.size == sorted.size -> note
                distinct.size <= 3 -> "${distinct.joinToString(", ")}: $note"
                else -> "${distinct.size} of ${sorted.size} libraries: $note"
            }
        }
        return sortedMapOf(
            "name" to name,
            "licence" to licences.joinToString("; "),
            "url" to if (key.startsWith("group:")) null else key,
            "packages" to sorted.map { m ->
                val p = m.lib.pom
                sortedMapOf("name" to p.coordinates.module, "version" to p.version, "licence" to m.licence.toString(), "source" to source(p))
            },
            "texts" to textIds,
            "notes" to notes,
        )
    }

    /** The library's own page: its website, else its repository, else its Maven Central entry. */
    private fun source(p: PomInfo): String =
        p.url?.takeIf { it.startsWith("http") } ?: p.scm?.let(::normaliseUrl)?.takeIf { it.startsWith("https://") }
            ?: "https://central.sonatype.com/artifact/${p.group}/${p.name}/${p.version}"

    /** `androidx.core`, `androidx.lifecycle` → `androidx`. */
    private fun commonPrefix(groups: List<String>): String? {
        val split = groups.map { it.split('.') }
        val common = split.reduce { a, b -> a.zip(b).takeWhile { (x, y) -> x == y }.map { it.first } }
        return common.joinToString(".").takeIf { common.isNotEmpty() && (common.size > 1 || common[0] !in setOf("com", "org", "net", "io", "dev")) }
    }
}

/** A JSON writer whose output is the same for the same input: maps written as given (use sorted maps). */
object Json {
    fun write(v: Any?, indent: String = ""): String = when (v) {
        null -> "null"
        is String -> quote(v)
        is Number, is Boolean -> v.toString()
        is Map<*, *> -> if (v.isEmpty()) "{}" else {
            val inner = "$indent  "
            v.entries.joinToString(",\n", "{\n", "\n$indent}") { (k, x) -> "$inner${quote(k.toString())}: ${write(x, inner)}" }
        }
        is Iterable<*> -> if (!v.iterator().hasNext()) "[]" else {
            val inner = "$indent  "
            v.joinToString(",\n", "[\n", "\n$indent]") { "$inner${write(it, inner)}" }
        }
        else -> error("can't write ${v::class} as JSON")
    }

    fun quote(s: String): String = buildString {
        append('"')
        for (c in s) when {
            c == '"' -> append("\\\"")
            c == '\\' -> append("\\\\")
            c == '\n' -> append("\\n")
            c == '\r' -> append("\\r")
            c == '\t' -> append("\\t")
            c < ' ' -> append("\\u%04x".format(c.code))
            else -> append(c)
        }
        append('"')
    }
}
