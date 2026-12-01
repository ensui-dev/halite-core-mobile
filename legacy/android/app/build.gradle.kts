plugins {
    id("com.android.application")
}

android {
    namespace = "dev.ensui.halite"
    compileSdk = 36
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "dev.ensui.halite"
        // Android 11+: per-use authentication by biometrics OR the device PIN (decided for M1;
        // Android 9-10 can bind a key to biometrics only).
        minSdk = 30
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
