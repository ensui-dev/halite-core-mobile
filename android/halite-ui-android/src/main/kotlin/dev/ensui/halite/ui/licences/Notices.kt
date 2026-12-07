package dev.ensui.halite.ui.licences

import android.content.Context

/**
 * The open-source notices an app ships: every `assets/halite/licences-*.json` (format 1),
 * written at build time by the core's tools. `licences-rust.json` comes with the core AAR,
 * `licences-android.json` from the Gradle plugin `dev.ensui.halite.licences`; each kind is a
 * section, in the order the design gives ("Icons", "Rust libraries", "Android libraries",
 * "Swift packages").
 */
data class Notices(val sections: List<NoticeSection>, val texts: Map<String, String>) {
    /** The texts of one group, in order. */
    fun textsOf(group: NoticeGroup): List<String> = group.texts.mapNotNull { texts[it] }
}

data class NoticeSection(val kind: String, val title: String, val groups: List<NoticeGroup>)

/** One project (crates or libraries that come from the same source), as one row. */
data class NoticeGroup(
    val name: String,
    val licence: String,
    val url: String?,
    val packages: List<NoticePackage>,
    val texts: List<String>,
    val notes: List<String>,
)

data class NoticePackage(val name: String, val version: String, val licence: String, val source: String?)

object HaliteLicences {
    /** Section titles by kind, in display order (vault.md, Settings → About). */
    val KINDS: List<Pair<String, String>> = listOf(
        "icons" to "Icons",
        "rust" to "Rust libraries",
        "android" to "Android libraries",
        "swift" to "Swift packages",
    )

    /** Reads the app's notices from its assets. */
    fun load(context: Context): Notices {
        val assets = context.assets
        val names = assets.list("halite").orEmpty().filter { it.startsWith("licences-") && it.endsWith(".json") }
        return parse(names.sorted().map { n -> assets.open("halite/$n").use { it.readBytes().toString(Charsets.UTF_8) } })
    }

    /**
     * Merges notices files. Text ids are hashes of the text, the same in every file, so a text
     * two files share is kept once.
     *
     * @throws IllegalStateException for a file that isn't format 1: the build wrote it, so a
     *   mismatch is a bug to see, not notices to drop quietly.
     */
    fun parse(files: List<String>): Notices {
        val texts = sortedMapOf<String, String>()
        val byKind = linkedMapOf<String, MutableList<NoticeGroup>>()
        for (file in files) {
            val root = MiniJson.parse(file) as? Map<*, *> ?: error("a notices file isn't a JSON object")
            check((root["format"] as? Number)?.toInt() == 1) { "a notices file has format ${root["format"]}, not 1" }
            val kind = root["kind"] as? String ?: error("a notices file has no kind")
            (root["texts"] as? Map<*, *>)?.forEach { (k, v) -> texts[k as String] = v as String }
            val groups = (root["groups"] as? List<*>).orEmpty().map { g -> group(g as Map<*, *>) }
            byKind.getOrPut(kind) { mutableListOf() } += groups
        }
        val known = KINDS.map { it.first }
        val sections = (known.filter { it in byKind } + byKind.keys.filter { it !in known }).map { kind ->
            NoticeSection(
                kind = kind,
                title = KINDS.firstOrNull { it.first == kind }?.second ?: kind,
                groups = byKind.getValue(kind).sortedBy { it.name.lowercase() },
            )
        }
        return Notices(sections, texts)
    }

    private fun group(g: Map<*, *>): NoticeGroup = NoticeGroup(
        name = g["name"] as String,
        licence = g["licence"] as String,
        url = g["url"] as? String,
        packages = (g["packages"] as? List<*>).orEmpty().map { p ->
            p as Map<*, *>
            NoticePackage(p["name"] as String, p["version"] as String, p["licence"] as String, p["source"] as? String)
        },
        texts = (g["texts"] as? List<*>).orEmpty().map { it as String },
        notes = (g["notes"] as? List<*>).orEmpty().map { it as String },
    )
}

/**
 * Just enough JSON for the notices files (objects, arrays, strings, numbers, true, false,
 * null), so the theme library needs no JSON dependency; Android's org.json isn't usable in
 * plain JVM tests.
 */
internal object MiniJson {
    fun parse(s: String): Any? {
        val p = P(s)
        val v = p.value()
        p.space()
        require(p.i == s.length) { "JSON: something after the end at ${p.i}" }
        return v
    }

    private class P(val s: String) {
        var i = 0

        fun space() { while (i < s.length && s[i].isWhitespace()) i++ }

        fun value(): Any? {
            space()
            require(i < s.length) { "JSON: it ends where a value should be" }
            return when (s[i]) {
                '{' -> obj()
                '[' -> arr()
                '"' -> str()
                't' -> word("true", true)
                'f' -> word("false", false)
                'n' -> word("null", null)
                else -> num()
            }
        }

        fun word(w: String, v: Any?): Any? {
            require(s.startsWith(w, i)) { "JSON: unexpected text at $i" }
            i += w.length
            return v
        }

        fun obj(): Map<String, Any?> {
            val out = LinkedHashMap<String, Any?>()
            i++
            space()
            if (s[i] == '}') { i++; return out }
            while (true) {
                space()
                val k = str()
                space()
                require(s[i] == ':') { "JSON: expected : at $i" }
                i++
                out[k] = value()
                space()
                when (s[i++]) {
                    ',' -> continue
                    '}' -> return out
                    else -> throw IllegalArgumentException("JSON: expected , or } at ${i - 1}")
                }
            }
        }

        fun arr(): List<Any?> {
            val out = mutableListOf<Any?>()
            i++
            space()
            if (s[i] == ']') { i++; return out }
            while (true) {
                out += value()
                space()
                when (s[i++]) {
                    ',' -> continue
                    ']' -> return out
                    else -> throw IllegalArgumentException("JSON: expected , or ] at ${i - 1}")
                }
            }
        }

        fun str(): String {
            require(s[i] == '"') { "JSON: expected a string at $i" }
            i++
            val b = StringBuilder()
            while (true) {
                val c = s[i++]
                when (c) {
                    '"' -> return b.toString()
                    '\\' -> when (val e = s[i++]) {
                        'n' -> b.append('\n'); 't' -> b.append('\t'); 'r' -> b.append('\r')
                        'b' -> b.append('\b'); 'f' -> b.append('\u000c')
                        'u' -> { b.append(s.substring(i, i + 4).toInt(16).toChar()); i += 4 }
                        else -> b.append(e) // " \ /
                    }
                    else -> b.append(c)
                }
            }
        }

        fun num(): Number {
            val start = i
            while (i < s.length && (s[i].isDigit() || s[i] in "+-.eE")) i++
            val t = s.substring(start, i)
            require(t.isNotEmpty()) { "JSON: unexpected character at $start" }
            return t.toLongOrNull() ?: t.toDouble()
        }
    }
}
