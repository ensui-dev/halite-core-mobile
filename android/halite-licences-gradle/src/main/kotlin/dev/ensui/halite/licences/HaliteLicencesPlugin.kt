package dev.ensui.halite.licences

import com.android.build.api.variant.ApplicationAndroidComponentsExtension
import java.io.File
import java.io.Serializable
import org.gradle.api.DefaultTask
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.artifacts.ArtifactCollection
import org.gradle.api.artifacts.Configuration
import org.gradle.api.artifacts.component.ModuleComponentIdentifier
import org.gradle.api.artifacts.component.ProjectComponentIdentifier
import org.gradle.api.artifacts.dsl.DependencyHandler
import org.gradle.api.artifacts.result.ResolvedArtifactResult
import org.gradle.api.artifacts.result.ResolvedComponentResult
import org.gradle.api.attributes.Attribute
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.MapProperty
import org.gradle.api.provider.Property
import org.gradle.api.provider.Provider
import org.gradle.api.tasks.CacheableTask
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import org.gradle.maven.MavenModule
import org.gradle.maven.MavenPomArtifact

/**
 * `haliteLicences { … }` in an app's build. The allowed licences are the suite's policy
 * ([Policy.SUITE_ALLOW], equal to the core's deny.toml) and an app can't replace them: it can
 * only allow more for one named library, with a reason in its build, as deny.toml does.
 * Our own libraries (group `dev.ensui.halite`) are left out.
 */
abstract class HaliteLicencesExtension {
    /** Group prefixes of our own libraries: they're the app, not notices (their dependencies still count). */
    abstract val ours: ListProperty<String>

    /** `group:name` → SPDX expression, for a POM that names no licence or names it vaguely. */
    abstract val licences: MapProperty<String, String>

    /** `group:name` → extra licences allowed for that library only (like deny.toml's exceptions). */
    abstract val exceptions: MapProperty<String, List<String>>

    /** Sets a library's licence, after reading its terms. */
    fun licence(module: String, spdx: String) = licences.put(module, spdx)

    /** Allows more licences for one library only. */
    fun exception(module: String, vararg spdx: String) = exceptions.put(module, spdx.toList())
}

/** The POMs of the libraries a classpath holds, parents applied, and what couldn't be read. */
data class Resolved(val poms: List<PomInfo>, val problems: List<String>) : Serializable {
    companion object { private const val serialVersionUID = 1L }
}

/** Writes `halite/licences-<kind>.json` for one classpath. Fails, listing every problem, on any gap. */
@CacheableTask
abstract class HaliteLicencesTask : DefaultTask() {
    @get:Input abstract val kind: Property<String>
    @get:Input abstract val resolved: Property<Resolved>

    /** The libraries' archives (JARs, AARs' classes.jar), for the licence files they carry. */
    @get:InputFiles @get:PathSensitive(PathSensitivity.NAME_ONLY) abstract val archives: ConfigurableFileCollection

    /** For each archive, in the same order: `group:name:version`, or `file:<name>` for a file dependency. */
    @get:Input abstract val archiveOwners: ListProperty<String>

    @get:Input abstract val allow: ListProperty<String>
    @get:Input abstract val exceptions: MapProperty<String, List<String>>
    @get:Input abstract val licences: MapProperty<String, String>
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty

    @TaskAction
    fun write() {
        val r = resolved.get()
        val problems = r.problems.toMutableList()
        val byOwner = archiveOwners.get().zip(archives.files.toList()).groupBy({ it.first }, { it.second })
        for (owner in byOwner.keys.filter { it.startsWith("file:") }) {
            problems += "${owner.removePrefix("file:")}: a file dependency has no POM to say its licence. Publish it to a Maven repository with one."
        }
        val libraries = r.poms.map { pom -> Library(pom, byOwner[pom.coordinates.toString()].orEmpty().flatMap(Texts::inArchive)) }
        val json = try {
            if (problems.isNotEmpty()) throw Report.Problems(problems)
            Report.build(kind.get(), libraries, Policy(allow.get(), exceptions.get()), licences.get())
        } catch (e: Report.Problems) {
            throw IllegalStateException(
                "The open-source notices can't be written:\n" + e.all.joinToString("\n") { "  - $it" },
            )
        }
        val out = outputDirectory.get().asFile.resolve("halite/licences-${kind.get()}.json")
        out.parentFile.mkdirs()
        out.writeText(json)
        logger.lifecycle("${out.path}: ${libraries.size} libraries")
    }
}

// Top-level, not members: lambdas the configuration cache stores mustn't capture the plugin.
private fun isOurs(a: ResolvedArtifactResult, ours: List<String>): Boolean =
    (a.id.componentIdentifier as? ModuleComponentIdentifier)?.let { id -> ours.any { id.group == it || id.group.startsWith("$it.") } } ?: false

private fun owner(a: ResolvedArtifactResult): String = when (val id = a.id.componentIdentifier) {
    is ModuleComponentIdentifier -> "${id.group}:${id.module}:${id.version}"
    else -> "file:${a.file.name}"
}

/**
 * `dev.ensui.halite.licences`: for each variant of an Android app, generates
 * `assets/halite/licences-android.json` from the variant's runtime classpath (what the APK
 * ships), next to the core's `licences-rust.json` from the core AAR. On a plain JVM project it
 * adds the task `haliteLicences` for `runtimeClasspath`.
 */
class HaliteLicencesPlugin : Plugin<Project> {
    override fun apply(project: Project) {
        val ext = project.extensions.create("haliteLicences", HaliteLicencesExtension::class.java)
        ext.ours.convention(listOf("dev.ensui.halite"))

        project.plugins.withId("com.android.application") {
            val components = project.extensions.getByType(ApplicationAndroidComponentsExtension::class.java)
            components.onVariants { variant ->
                val task = project.tasks.register(
                    "haliteLicences${variant.name.replaceFirstChar { it.uppercase() }}", HaliteLicencesTask::class.java,
                ) { t ->
                    // Whole AARs (licence files sit at their top level as well as in classes.jar) and JARs.
                    val incoming = variant.runtimeConfiguration.incoming
                    val type = Attribute.of("artifactType", String::class.java)
                    val views = listOf("aar", "jar").map { kind ->
                        incoming.artifactView { v -> v.lenient(true); v.attributes { it.attribute(type, kind) } }.artifacts
                    }
                    configure(t, project, ext, "android", variant.runtimeConfiguration, views)
                }
                variant.sources.assets?.addGeneratedSourceDirectory(task, HaliteLicencesTask::outputDirectory)
            }
        }
        project.plugins.withId("java") {
            project.tasks.register("haliteLicences", HaliteLicencesTask::class.java) { t ->
                val config = project.configurations.getByName("runtimeClasspath")
                configure(t, project, ext, "jvm", config, listOf(config.incoming.artifacts))
                t.outputDirectory.convention(project.layout.buildDirectory.dir("generated/haliteLicences"))
            }
        }
    }

    private fun configure(
        t: HaliteLicencesTask, project: Project, ext: HaliteLicencesExtension, kind: String,
        config: Configuration, artifacts: List<ArtifactCollection>,
    ) {
        t.group = "build"
        t.description = "Writes the open-source notices for the libraries on the $kind runtime classpath."
        t.kind.set(kind)
        t.allow.set(Policy.SUITE_ALLOW)
        t.exceptions.set(ext.exceptions)
        t.licences.set(ext.licences)
        val ours = ext.ours
        val all: Provider<Set<ResolvedArtifactResult>> = artifacts.map { it.resolvedArtifacts }.reduce { a, b -> a.zip(b) { x, y -> x + y } }
        val shipped: Provider<List<ResolvedArtifactResult>> = all.map { all ->
            all.filter { a -> a.id.componentIdentifier !is ProjectComponentIdentifier && !isOurs(a, ours.get()) }
                .sortedBy { it.file.path }
        }
        t.archives.from(shipped.map { list -> list.map { it.file } })
        t.archiveOwners.set(shipped.map { list -> list.map { owner(it) } })
        val dependencies = project.dependencies
        val root = config.incoming.resolutionResult.rootComponent
        // Resolved when the task's inputs are computed (stored by the configuration cache).
        t.resolved.set(project.provider { resolvePoms(dependencies, modules(root.get(), ours.get())) })
    }

    /** Every module the classpath resolved to, except ours and the build's own projects. */
    private fun modules(root: ResolvedComponentResult, ours: List<String>): List<Coordinates> {
        val seen = mutableSetOf<ResolvedComponentResult>()
        val queue = ArrayDeque(listOf(root))
        val out = sortedSetOf(compareBy<Coordinates> { it.toString() })
        while (queue.isNotEmpty()) {
            val c = queue.removeFirst()
            if (!seen.add(c)) continue
            (c.id as? ModuleComponentIdentifier)?.let { id ->
                if (ours.none { id.group == it || id.group.startsWith("$it.") }) out += Coordinates(id.group, id.module, id.version)
            }
            c.dependencies.forEach { d ->
                (d as? org.gradle.api.artifacts.result.ResolvedDependencyResult)?.let { queue += it.selected }
            }
        }
        return out.toList()
    }

    /** Each module's POM and its parents' (licences are often only in a parent). */
    private fun resolvePoms(dependencies: DependencyHandler, modules: List<Coordinates>): Resolved {
        val raw = mutableMapOf<Coordinates, PomInfo?>()
        val problems = mutableListOf<String>()
        fun fetch(wanted: Collection<Coordinates>) {
            val todo = wanted.filter { it !in raw }.distinct()
            if (todo.isEmpty()) return
            val q = dependencies.createArtifactResolutionQuery()
            todo.forEach { q.forModule(it.group, it.name, it.version) }
            val results = q.withArtifacts(MavenModule::class.java, MavenPomArtifact::class.java).execute()
            val files = mutableMapOf<Coordinates, File>()
            for (c in results.resolvedComponents) {
                val id = c.id as? ModuleComponentIdentifier ?: continue
                val pom = c.getArtifacts(MavenPomArtifact::class.java).filterIsInstance<ResolvedArtifactResult>().firstOrNull() ?: continue
                files[Coordinates(id.group, id.module, id.version)] = pom.file
            }
            for (c in todo) {
                raw[c] = files[c]?.let { f -> runCatching { PomInfo.parse(f) }.getOrElse { problems += "$c: its POM can't be read (${it.message})"; null } }
            }
            fetch(raw.values.mapNotNull { it?.parent }.filter { it !in raw })
        }
        fetch(modules)
        fun merged(c: Coordinates, depth: Int = 0): PomInfo? {
            val pom = raw[c] ?: return null
            val parent = pom.parent?.takeIf { depth < 20 }?.let { merged(it, depth + 1) } ?: return pom
            return pom.inheriting(parent)
        }
        val poms = modules.mapNotNull { c ->
            merged(c) ?: null.also { if (raw[c] == null && problems.none { it.startsWith("$c:") }) problems += "$c: no POM found in the build's repositories" }
        }
        return Resolved(poms, problems)
    }
}
