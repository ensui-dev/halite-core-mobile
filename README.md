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
| `licences/texts/` | Standard SPDX licence texts, for crates that publish no licence file. |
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

```sh
cargo run -p halite-licences -- --root halite-mobile-ffi \
  --target aarch64-linux-android --target x86_64-linux-android --out licences-rust.json
```

Android builds need the SDK and NDK r30 (`ANDROID_HOME`, default `~/Android/Sdk`), a JDK,
`rustup target add aarch64-linux-android x86_64-linux-android` and `cargo install cargo-ndk`.
