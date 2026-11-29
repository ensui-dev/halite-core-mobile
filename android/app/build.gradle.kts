plugins {
    id("com.android.application")
}

android {
    namespace = "dev.ensui.halite"
    compileSdk = 36
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "dev.ensui.halite"
        // Android 9+: BiometricPrompt (decided for M1).
        minSdk = 28
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += listOf("arm64-v8a") }
    }

    buildTypes {
        release {
            // Signed outside Gradle (android/build.sh): the debug keystore for testing, the
            // owner's release key for distribution.
            isMinifyEnabled = false
        }
    }

    // cargo-ndk puts libhalite_app.so in src/main/jniLibs, Gradle's default (android/build.sh).
}
