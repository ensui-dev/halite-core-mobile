#!/usr/bin/env bash
# Builds the core for Apple platforms (on a Mac with Xcode): the static library for iOS
# devices, the iOS simulators (Intel and Apple silicon) and macOS (for `swift test`), the
# Swift bindings with UniFFI, and HaliteCoreFFI.xcframework. Then the Swift package in
# apple/ uses them.
#
#   scripts/build-apple.sh [test]
set -euo pipefail
cd "$(dirname "$0")/.."

export DEVELOPER_DIR=${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}
# The same minimums as apple/Package.swift (iOS 26: owner decision DM5), so the Rust
# objects link without version warnings.
export IPHONEOS_DEPLOYMENT_TARGET=26.0
export MACOSX_DEPLOYMENT_TARGET=14.0
CARGO=${CARGO:-cargo}
command -v "$CARGO" >/dev/null || CARGO="$HOME/.cargo/bin/cargo"

TARGETS=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin)
for t in "${TARGETS[@]}"; do
  "${CARGO%cargo}rustup" target add "$t" >/dev/null 2>&1 || true
  "$CARGO" build --release -p halite-mobile-ffi --lib --target "$t"
done

OUT=apple/build
rm -rf "$OUT" apple/HaliteCoreFFI.xcframework
mkdir -p "$OUT/headers" "$OUT/sim" "$OUT/macos"
lib() { echo "target/$1/release/libhalite_mobile_ffi.a"; }

# The bindings, from the macOS dynamic library (the same exported API).
host=$(rustc -vV | sed -n 's/^host: //p')
"$CARGO" run -q -p halite-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "target/$host/release/libhalite_mobile_ffi.dylib" --language swift --no-format --out-dir "$OUT/swift" \
  2>/dev/null || "$CARGO" run -q --release -p halite-mobile-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "target/release/libhalite_mobile_ffi.dylib" --language swift --no-format --out-dir "$OUT/swift"
cp "$OUT/swift/HaliteCoreFFI.h" "$OUT/headers/"
cp "$OUT/swift/HaliteCoreFFI.modulemap" "$OUT/headers/module.modulemap"
mkdir -p apple/Sources/HaliteCore  # only the generated file lives there, and it is gitignored
cp "$OUT/swift/HaliteCore.swift" apple/Sources/HaliteCore/HaliteCore.swift

# One library per platform: the simulators and macOS each combine their two architectures.
lipo -create "$(lib aarch64-apple-ios-sim)" "$(lib x86_64-apple-ios)" -output "$OUT/sim/libhalite_mobile_ffi.a"
lipo -create "$(lib aarch64-apple-darwin)" "$(lib x86_64-apple-darwin)" -output "$OUT/macos/libhalite_mobile_ffi.a"
xcodebuild -create-xcframework \
  -library "$(lib aarch64-apple-ios)" -headers "$OUT/headers" \
  -library "$OUT/sim/libhalite_mobile_ffi.a" -headers "$OUT/headers" \
  -library "$OUT/macos/libhalite_mobile_ffi.a" -headers "$OUT/headers" \
  -output apple/HaliteCoreFFI.xcframework >/dev/null
echo "XCFramework: apple/HaliteCoreFFI.xcframework"

# The notices for the Rust code in the iOS libraries (the apps show them in Settings → About).
"$CARGO" run -q -p halite-licences -- --root halite-mobile-ffi \
  --target aarch64-apple-ios --target aarch64-apple-ios-sim --target x86_64-apple-ios \
  --out apple/build/licences-rust.json

if [ "${1:-}" = test ]; then
  (cd apple && swift test)
fi
