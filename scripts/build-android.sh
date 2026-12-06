#!/usr/bin/env bash
# Builds the core for Android: libhalite_mobile_ffi.so for phones (arm64-v8a) and the
# emulator (x86_64) with cargo-ndk, the Kotlin bindings with UniFFI, the open-source notices
# for the Rust code in it (halite-licences), and (with "test") the desktop library the JVM
# tests load. Then Gradle assembles the AARs (the core, and the suite's Compose theme,
# halite-ui-android).
#
#   scripts/build-android.sh [--release] [test]
#
# Needs ANDROID_HOME (default ~/Android/Sdk) with NDK 30.
set -euo pipefail
cd "$(dirname "$0")/.."

export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/30.0.16248370}
export JAVA_HOME=${JAVA_HOME:-/usr/lib/jvm/default}

PROFILE=debug
CARGO_FLAGS=()
TEST=no
for arg in "$@"; do
  case "$arg" in
    --release) PROFILE=release; CARGO_FLAGS+=(--release) ;;
    test) TEST=yes ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done

LIB=android/halite-core-android
rm -rf "$LIB/build/jniLibs" "$LIB/build/generated/uniffi" "$LIB/build/generated/licences"
cargo ndk --platform 30 -t arm64-v8a -t x86_64 -o "$LIB/build/jniLibs" build "${CARGO_FLAGS[@]}" -p halite-mobile-ffi --lib

# The bindings come from the desktop build (same exported API); it's also what the JVM tests load.
cargo build -p halite-mobile-ffi --lib
cargo run -q -p halite-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libhalite_mobile_ffi.so --language kotlin --no-format \
  --out-dir "$LIB/build/generated/uniffi"

# The notices for the Rust code the .so files hold, as an asset of the AAR: it merges into
# every app's assets (halite/licences-rust.json), for Settings → About → Licences. A crate
# whose licence can't be accounted for stops the build.
cargo run -q -p halite-licences -- --root halite-mobile-ffi \
  --target aarch64-linux-android --target x86_64-linux-android \
  --out "$LIB/build/generated/licences/halite/licences-rust.json"

cd android
if [ "$TEST" = yes ]; then
  ./gradlew --no-daemon -q :halite-core-android:testDebugUnitTest :halite-ui-android:testDebugUnitTest :halite-licences-gradle:test
fi
./gradlew --no-daemon -q ":halite-core-android:assemble${PROFILE^}" ":halite-ui-android:assemble${PROFILE^}"
AAR="halite-core-android/build/outputs/aar/halite-core-android-$PROFILE.aar"
unzip -l "$AAR" | grep -q "assets/halite/licences-rust.json" || { echo "the AAR has no licences-rust.json" >&2; exit 1; }
UI_AAR="halite-ui-android/build/outputs/aar/halite-ui-android-$PROFILE.aar"
unzip -l "$UI_AAR" | grep -q "assets/halite/licences-icons.json" || { echo "the theme AAR has no licences-icons.json" >&2; exit 1; }
echo "AAR: android/$LIB/build/outputs/aar/" | sed 's#android/android/#android/#'
