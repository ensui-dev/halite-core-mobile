# Halite app

The Halite suite on your phone (Android and iOS), written fully in Rust: an authenticator
for two-factor codes, a dashboard for the suite's apps, and a management tool, designed for
phones first.

**Status: M1 (encrypted authenticator with biometrics), in progress.** UI stack: Slint,
chosen after Phase 0 (`prototypes/RESULTS.md`). Slint is pinned to its open Android
accessibility series (AccessKit) until a release ships it.

| Path | What |
|---|---|
| `crates/halite-app-core` | Platform-independent core: accounts, `otpauth://` import, codes (TOTP from `halite-auth`). |
| `crates/halite-app` | The app: Slint UI, desktop runner, Android entry point. |
| `android/` | The Android shell: Gradle project (NativeActivity loading `libhalite_app.so`), `build.sh`. |
| `prototypes/` | Phase 0: Slint, Dioxus and Tauri prototypes, measurement scripts, results. |

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check advisories bans licenses sources
cargo run -p halite-app            # desktop window
android/build.sh                   # release APK (arm64), signed with the test key
```

Android builds need the SDK and NDK r30 (`ANDROID_HOME`, default `~/Android/Sdk`), a JDK,
`rustup target add aarch64-linux-android` and `cargo install cargo-ndk`.

Milestones: M1 encrypted TOTP vault with biometrics; M2 sign-in through Halite ID and the
suite dashboard; M3 push notifications (APNs/FCM).
