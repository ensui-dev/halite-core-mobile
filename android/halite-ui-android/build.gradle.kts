// The suite's Compose theme for every Halite Android app: colours generated from the
// design tokens (scripts/gen-ui-tokens.py), never dynamic colour (DM2). Published with the
// core as dev.ensui.halite:halite-ui-android.
plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.plugin.compose")
    id("maven-publish")
}

android {
    namespace = "dev.ensui.halite.ui"
    compileSdk = 36
    defaultConfig { minSdk = 30 }
    buildFeatures { compose = true }
    publishing {
        singleVariant("release") { withSourcesJar() }
    }
}

dependencies {
    api(platform("androidx.compose:compose-bom:2025.06.00"))
    // 1.4: the ColorScheme's Fixed slots, which the tokens fill.
    api("androidx.compose.material3:material3:1.4.0")
    api("androidx.compose.ui:ui")
    testImplementation("junit:junit:4.13.2")
}

publishing {
    publications {
        register<MavenPublication>("release") {
            groupId = "dev.ensui.halite"
            artifactId = "halite-ui-android"
            version = providers.gradleProperty("coreVersion").getOrElse("0.0.0-dev")
            afterEvaluate { from(components["release"]) }
        }
    }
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
