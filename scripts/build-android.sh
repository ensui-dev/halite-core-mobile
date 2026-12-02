#!/usr/bin/env bash
# Builds the core for Android: libhalite_mobile_ffi.so for phones (arm64-v8a) and the
# emulator (x86_64) with cargo-ndk, the Kotlin bindings with UniFFI, and (with "test") the
# desktop library the JVM tests load. Then Gradle assembles the AARs (the core, and the
# suite's Compose theme, halite-ui-android).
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
rm -rf "$LIB/build/jniLibs" "$LIB/build/generated/uniffi"
cargo ndk --platform 30 -t arm64-v8a -t x86_64 -o "$LIB/build/jniLibs" build "${CARGO_FLAGS[@]}" -p halite-mobile-ffi --lib

# The bindings come from the desktop build (same exported API); it's also what the JVM tests load.
cargo build -p halite-mobile-ffi --lib
cargo run -q -p halite-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libhalite_mobile_ffi.so --language kotlin --no-format \
  --out-dir "$LIB/build/generated/uniffi"

cd android
if [ "$TEST" = yes ]; then
  ./gradlew --no-daemon -q :halite-core-android:testDebugUnitTest :halite-ui-android:testDebugUnitTest
fi
./gradlew --no-daemon -q ":halite-core-android:assemble${PROFILE^}" ":halite-ui-android:assemble${PROFILE^}"
echo "AAR: android/$LIB/build/outputs/aar/" | sed 's#android/android/#android/#'
