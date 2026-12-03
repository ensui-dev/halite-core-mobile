#!/bin/bash
# Builds the Android app: the Rust library with cargo-ndk, then the APK with Gradle.
#   android/build.sh [debug|release]      (default: release)
# Release APKs are signed with the owner's release key when these are set:
#   HALITE_RELEASE_KEYSTORE  the keystore file (keep it out of the repository)
#   HALITE_RELEASE_KEY_ALIAS the key's alias in it
#   HALITE_RELEASE_KS_PASS   its password, also the key's (PKCS12); read by apksigner from
#                            the environment, never put on a command line or printed
# Otherwise with the throwaway test keystore, when present (named halite-TEST-signed.apk:
# not for distribution), else left unsigned. Needs ANDROID_HOME (default ~/Android/Sdk)
# and JAVA_HOME.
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
  DIR=app/build/outputs/apk/release
  UNSIGNED=$DIR/app-release-unsigned.apk
  if [ -n "${HALITE_RELEASE_KEYSTORE:-}" ]; then
    : "${HALITE_RELEASE_KEY_ALIAS:?set the key alias}" "${HALITE_RELEASE_KS_PASS:?set the keystore password}"
    VERSION=$(sed -n 's/.*versionName = "\(.*\)".*/\1/p' app/build.gradle.kts)
    OUT=$DIR/halite-$VERSION.apk
    "$BT/apksigner" sign --ks "$HALITE_RELEASE_KEYSTORE" --ks-key-alias "$HALITE_RELEASE_KEY_ALIAS" \
      --ks-pass env:HALITE_RELEASE_KS_PASS --out "$OUT" "$UNSIGNED"
  elif [ -f ../prototypes/debug.keystore ]; then
    OUT=$DIR/halite-TEST-signed.apk
    "$BT/apksigner" sign --ks ../prototypes/debug.keystore --ks-pass pass:android --out "$OUT" "$UNSIGNED"
  else
    # No key here (e.g. in CI): leave the APK unsigned.
    echo "$UNSIGNED (unsigned)"
    exit 0
  fi
  rm -f "$OUT.idsig"
  # Fails the build if the signature doesn't verify for Android 11+ (minSdk 30).
  "$BT/apksigner" verify --min-sdk-version 30 "$OUT"
  echo "$OUT"
else
  ./gradlew --no-daemon -q assembleDebug
  echo app/build/outputs/apk/debug/app-debug.apk
fi
