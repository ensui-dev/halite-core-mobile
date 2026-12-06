package dev.ensui.halite.licences

import java.io.File
import java.io.Serializable
import javax.xml.XMLConstants
import javax.xml.parsers.DocumentBuilderFactory
import org.w3c.dom.Element

/** One `<license>` of a POM. */
data class PomLicence(val name: String?, val url: String?) : Serializable

/** What a module's POM says, after its parents filled in what it leaves out. */
data class PomInfo(
    val group: String,
    val name: String,
    val version: String,
    val displayName: String?,
    val url: String?,
    val scm: String?,
    val organisation: String?,
    val developers: List<String>,
    val licences: List<PomLicence>,
    val parent: Coordinates?,
) : Serializable {
    /** Where the licences came from: this POM or a parent (for the notes). */
    var licencesFrom: Coordinates? = null

    /** Fills in from the parent what this POM doesn't say. Licences come from the nearest POM that has them. */
    fun inheriting(p: PomInfo): PomInfo = copy(
        url = url ?: p.url,
        scm = scm ?: p.scm,
        organisation = organisation ?: p.organisation,
        developers = developers.ifEmpty { p.developers },
        licences = licences.ifEmpty { p.licences },
    ).also { it.licencesFrom = if (licences.isEmpty()) p.licencesFrom ?: p.coordinates else licencesFrom }

    val coordinates: Coordinates get() = Coordinates(group, name, version)

    companion object {
        private const val serialVersionUID = 1L

        /**
         * Reads a POM. XML from a repository is untrusted: no DTDs, no external entities.
         * `${...}` properties are filled from the POM's own `<properties>` and project values;
         * a value still holding an unknown property is dropped rather than shown half-filled.
         */
        fun parse(file: File): PomInfo = parse(file.readBytes())

        fun parse(bytes: ByteArray): PomInfo {
            val f = DocumentBuilderFactory.newInstance().apply {
                isNamespaceAware = false
                setFeature("http://apache.org/xml/features/disallow-doctype-decl", true)
                setFeature("http://xml.org/sax/features/external-general-entities", false)
                setFeature("http://xml.org/sax/features/external-parameter-entities", false)
                setFeature(XMLConstants.FEATURE_SECURE_PROCESSING, true)
                isXIncludeAware = false
                isExpandEntityReferences = false
            }
            val root = f.newDocumentBuilder().parse(bytes.inputStream()).documentElement
            fun Element.child(tag: String): Element? {
                var n = firstChild
                while (n != null) {
                    if (n is Element && n.tagName == tag) return n
                    n = n.nextSibling
                }
                return null
            }
            fun Element.children(tag: String): List<Element> {
                val out = mutableListOf<Element>()
                var n = firstChild
                while (n != null) {
                    if (n is Element && n.tagName == tag) out += n
                    n = n.nextSibling
                }
                return out
            }
            fun Element.text(tag: String): String? = child(tag)?.textContent?.trim()?.takeIf { it.isNotEmpty() }

            val parentEl = root.child("parent")
            val parent = parentEl?.let { p ->
                val g = p.text("groupId"); val a = p.text("artifactId"); val v = p.text("version")
                if (g != null && a != null && v != null) Coordinates(g, a, v) else null
            }
            val props = mutableMapOf<String, String>()
            root.child("properties")?.let { ps ->
                var n = ps.firstChild
                while (n != null) {
                    if (n is Element) props[n.tagName] = n.textContent.trim()
                    n = n.nextSibling
                }
            }
            val group = root.text("groupId") ?: parent?.group ?: error("the POM has no groupId")
            val artifact = root.text("artifactId") ?: error("the POM has no artifactId")
            val version = root.text("version") ?: parent?.version ?: error("the POM has no version")
            for ((k, v) in mapOf("project.groupId" to group, "project.artifactId" to artifact, "project.version" to version,
                "pom.groupId" to group, "pom.artifactId" to artifact, "pom.version" to version)) props.putIfAbsent(k, v)
            parent?.let { props.putIfAbsent("project.parent.version", it.version); props.putIfAbsent("project.parent.groupId", it.group) }

            fun fill(s: String?): String? {
                if (s == null) return null
                var out = s
                repeat(5) { out = Regex("\\$\\{([^}]+)}").replace(out!!) { m -> props[m.groupValues[1]] ?: m.value } }
                return out!!.takeUnless { it.contains("\${") }
            }

            val scmEl = root.child("scm")
            val scm = fill(scmEl?.text("url"))
                ?: fill(scmEl?.text("connection"))?.removePrefix("scm:")?.removePrefix("git:")
            return PomInfo(
                group = group,
                name = artifact,
                version = version,
                displayName = fill(root.text("name")),
                url = fill(root.text("url")),
                scm = scm,
                organisation = fill(root.child("organization")?.text("name")),
                developers = root.child("developers")?.children("developer").orEmpty()
                    .mapNotNull { d -> fill(d.text("name")) ?: fill(d.text("organization")) }
                    .distinct(),
                licences = root.child("licenses")?.children("license").orEmpty()
                    .map { PomLicence(fill(it.text("name")), fill(it.text("url"))) }
                    .filter { it.name != null || it.url != null },
                parent = parent,
            )
        }
    }
}

/** `group:name:version`. */
data class Coordinates(val group: String, val name: String, val version: String) : Serializable {
    val module: String get() = "$group:$name"
    override fun toString() = "$group:$name:$version"

    companion object {
        private const val serialVersionUID = 1L
    }
}
