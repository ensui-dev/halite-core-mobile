// The Gradle plugin dev.ensui.halite.licences: the open-source notices for the Java and
// Kotlin libraries an Android app ships, in the same format as the Rust core's (format 1),
// checked against the suite's licence policy. Our own tool, not a third-party plugin.
// Published to GitHub Packages as dev.ensui.halite:halite-licences-gradle (and the plugin
// marker), with the AARs.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("org.jetbrains.kotlin.jvm")
    id("java-gradle-plugin")
    id("maven-publish")
}

group = "dev.ensui.halite"
version = providers.gradleProperty("coreVersion").getOrElse("0.0.0-dev")

java {
    // The JDK the apps' builds run on can be older than ours.
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
    withSourcesJar()
}
kotlin { compilerOptions { jvmTarget.set(JvmTarget.JVM_17) } }

dependencies {
    // The Android Gradle plugin's public API, to add the notices to each variant's assets.
    compileOnly("com.android.tools.build:gradle-api:9.5.2")
    testImplementation("junit:junit:4.13.2")
    testImplementation(gradleTestKit())
}

gradlePlugin {
    plugins {
        register("haliteLicences") {
            id = "dev.ensui.halite.licences"
            implementationClass = "dev.ensui.halite.licences.HaliteLicencesPlugin"
            displayName = "Halite licences"
            description = "The open-source notices for the libraries an app ships, checked against a licence policy."
        }
    }
}

// The standard licence texts, shared with the Rust tool (licences/texts at the repository root).
tasks.processResources {
    from(rootDir.resolve("../licences/texts")) { into("dev/ensui/halite/licences/texts") }
}

tasks.test {
    // The policy test compares the plugin's default with the repository's deny.toml.
    systemProperty("halite.denyToml", rootDir.resolve("../deny.toml").absolutePath)
}

publishing {
    repositories {
        maven {
            name = "GitHubPackages"
            url = uri("https://maven.pkg.github.com/ensui-dev/halite-mobile-core")
            credentials {
                username = System.getenv("GITHUB_ACTOR")
                password = System.getenv("GITHUB_TOKEN")
            }
        }
    }
}
