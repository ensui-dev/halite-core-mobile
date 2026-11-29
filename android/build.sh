#!/bin/bash
# Builds the Android app: the Rust library with cargo-ndk, then the APK with Gradle.
#   android/build.sh [debug|release]      (default: release)
# Release APKs are signed with the throwaway debug keystore here (testing only); the owner's
# release key comes later. Needs ANDROID_HOME (default ~/Android/Sdk) and JAVA_HOME.
set -euo pipefail
cd "$(dirname "$0")"
PROFILE=${1:-release}
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/30.0.16248370}
export ANDROID_NDK_ROOT=$ANDROID_NDK_HOME
export JAVA_HOME=${JAVA_HOME:-/usr/lib/jvm/default}
# Slint compiles its Java helper against this platform's android.jar (it can't parse
# newer platform names such as android-37.0 on its own).
export ANDROID_JAR=${ANDROID_JAR:-$ANDROID_HOME/platforms/android-36/android.jar}
CARGO_FLAGS=(); [ "$PROFILE" = release ] && CARGO_FLAGS=(--release)
cargo ndk --platform 30 -t arm64-v8a -o app/src/main/jniLibs build "${CARGO_FLAGS[@]}" -p halite-app --lib
if [ "$PROFILE" = release ]; then
  ./gradlew --no-daemon -q assembleRelease
  BT=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
  UNSIGNED=app/build/outputs/apk/release/app-release-unsigned.apk
  KS=../prototypes/debug.keystore
  if [ -f "$KS" ]; then
    OUT=app/build/outputs/apk/release/halite-release.apk
    "$BT/apksigner" sign --ks "$KS" --ks-pass pass:android --out "$OUT" "$UNSIGNED"
    rm -f "$OUT.idsig"
    echo "$OUT"
  else
    # No test keystore here (it's git-ignored, e.g. in CI): leave the APK unsigned.
    echo "$UNSIGNED (unsigned)"
  fi
else
  ./gradlew --no-daemon -q assembleDebug
  echo app/build/outputs/apk/debug/app-debug.apk
fi
