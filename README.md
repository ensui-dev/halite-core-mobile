# Halite mobile core

The shared core of the Halite mobile apps: the Rust code every app uses (the encrypted
vault, accounts and codes, `otpauth://` import, backups, QR decoding, signing in through
Halite ID, the suite's APIs and signed requests), exported to Kotlin and Swift with UniFFI.
The apps themselves are native (Jetpack Compose, SwiftUI), one repository each, and get
this core as a package (an AAR from GitHub Packages, an XCFramework release asset).

**Status: N0 (the core API), in progress.** Decisions D49 to D58 in the suite docs.

| Path | What |
|---|---|
| `crates/halite-mobile` | The core: vault and its files, unlocked-vault session, accounts and codes, otpauth, backups, QR. |
| `crates/halite-mobile-net` | Sign-in through Halite ID (OIDC with PKCE), the Halite Deploy API, device-key request signing; an in-memory fake suite for tests. |
| `crates/halite-mobile-ffi` | The UniFFI exports and the binding generator (`uniffi-bindgen`). |
| `crates/halite-licences` | Build tool: the open-source notices for the Rust code an app ships (below). |
| `android/halite-licences-gradle` | Gradle plugin `sh.halite.licences`: the notices for an app's Java and Kotlin libraries (below). |
| `licences/texts/` | Standard SPDX licence texts, for packages that publish no licence file (both tools). |
| `android/` | Gradle project for the AARs `halite-core-android` (bindings + `libhalite_mobile_ffi.so`) and `halite-ui-android` (the suite's Compose theme), with their tests. |
| `apple/` | Swift package: `HaliteCore` (bindings + `HaliteCoreFFI.xcframework`, built by `scripts/build-apple.sh`) and `HaliteUI` (the suite's SwiftUI colours, type, radii, motion, icons and Licences screens; no dependency on the core), with their tests. |
| `design/icons/phosphor/` | The vendored Phosphor icons (MIT) the apps use; `scripts/gen-icons.py` turns them into Compose and SwiftUI icons (`scripts/svgpath.py` normalises the paths for Swift) and the "Icons" notices. |
| `design/tokens/` | A copy of the approved design tokens (`SOURCE` names the design commit); `scripts/gen-ui-tokens.py` generates both themes from them (Kotlin and Swift). |
| `scripts/` | `build-android.sh` (the .so files, the bindings, the AAR). |
| `fuzz/` | Fuzz targets for the vault, backup, otpauth and QR parsers. |
| `legacy/` | The frozen Slint app and the phase-0 prototypes: reference only, not built. |

```sh
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check advisories bans licenses sources
scripts/build-android.sh test      # .so files, Kotlin bindings, Kotlin tests, debug AAR
```

## Open-source notices

`halite-licences` writes the notices for the Rust code in the library an app loads; the
Android build puts them in the core AAR (`assets/halite/licences-rust.json`, merged into
every app), the Apple build next to the XCFramework. It is our own tool, not a third-party
plugin, and stricter than one:

- Only what ships: crates compiled into `halite-mobile-ffi` for the app's platforms, with
  features resolved as the build resolves them. Dev, build and test dependencies, and our
  own crates, are left out; proc-macros count (their output is in the library).
- Every licence is checked against `deny.toml`, the same policy `cargo deny` uses.
- Each crate's own licence and NOTICE files are kept, including those of code it bundles
  (`third_party/`, `vendor/`). A licence the crate publishes no text for gets the standard
  SPDX text with the crate's authors on the copyright line, and a note saying so.
- Anything it can't account for (no licence, not an SPDX expression, not allowed, no text)
  stops the build, listing every problem at once.
- The output is deterministic: crates grouped by project, each text stored once.

The apps' Java and Kotlin libraries get the same from our Gradle plugin, which writes
`assets/halite/licences-android.json` for each variant (from what the APK ships):

```kotlin
plugins { id("sh.halite.licences") version "<core version>" }
haliteLicences {
    // Only when a POM names its licence vaguely or not at all, after reading the terms:
    licence("com.example:lib", "BSD-3-Clause")
}
```

It reads each library's POM and its parents', and the licence files in the whole AAR or
JAR (AndroidX keeps them under `META-INF/androidx/`). Several licences in a POM are read as
all applying, the reading that can't understate what's owed, unless the project states a
choice (JNA's "LGPL-2.1-or-later OR Apache-2.0" is built in). Links to bundled code
(libyuv in CameraX) name that code's licence and authors. A name and link that disagree,
or a vague name ("BSD"), stop the build with the line to add. Works with the configuration
cache.

```sh
cargo run -p halite-licences -- --root halite-mobile-ffi \
  --target aarch64-linux-android --target x86_64-linux-android --out licences-rust.json
```

Android builds need the SDK and NDK r30 (`ANDROID_HOME`, default `~/Android/Sdk`), a JDK,
`rustup target add aarch64-linux-android x86_64-linux-android` and `cargo install cargo-ndk`.

## AI usage

Halite is built with AI assistance, and every change is reviewed by a person before it is merged. See [AI_USAGE.md](AI_USAGE.md).
