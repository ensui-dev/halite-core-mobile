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
| `android/` | Gradle project for the AARs `halite-core-android` (bindings + `libhalite_mobile_ffi.so`) and `halite-ui-android` (the suite's Compose theme), with their tests. |
| `design/tokens/` | A copy of the approved design tokens (`SOURCE` names the design commit); `scripts/gen-ui-tokens.py` generates the theme's colours from them. |
| `scripts/` | `build-android.sh` (the .so files, the bindings, the AAR). |
| `fuzz/` | Fuzz targets for the vault, backup, otpauth and QR parsers. |
| `legacy/` | The frozen Slint app and the phase-0 prototypes: reference only, not built. |

```sh
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check advisories bans licenses sources
scripts/build-android.sh test      # .so files, Kotlin bindings, Kotlin tests, debug AAR
```

Android builds need the SDK and NDK r30 (`ANDROID_HOME`, default `~/Android/Sdk`), a JDK,
`rustup target add aarch64-linux-android x86_64-linux-android` and `cargo install cargo-ndk`.
