pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "halite-mobile-core"
// The Rust core for Android apps: the UniFFI Kotlin bindings plus libhalite_mobile_ffi.so.
include(":halite-core-android")
// The suite's Compose theme, generated from the design tokens.
include(":halite-ui-android")
// The Gradle plugin dev.ensui.halite.licences: the open-source notices for an app's Java and
// Kotlin libraries.
include(":halite-licences-gradle")
