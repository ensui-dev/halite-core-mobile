# Phase 0 results: Slint vs Dioxus vs Tauri + Leptos

The same small authenticator (codes with a shared countdown, add from an `otpauth://`
link, settings), built three times on the shared `halite-app-core`, and measured on one
Android device. Measured 2026-11-28/29.

## Test device

HiBy M500 (an Android music player with phone-class hardware): Android 14 (API 34),
Qualcomm SM6225 (Snapdragon 680 class), 3.7 GB RAM, 720×1280 at 60 Hz, system WebView
113 (`com.android.webview`, from 2023, not updated through Google Play). Japanese locale,
Gboard. An entry-level phone in performance terms, so differences show.

## Builds

Release builds, arm64 only, `opt-level = "s"`, LTO, one codegen unit, stripped, signed
with a throwaway debug key (`prototypes/debug.keystore`, git-ignored).

| | Slint 1.19.1 | Dioxus 0.7.10 (dx 0.7.11) | Tauri 2.13 + Leptos 0.8.23 |
|---|---|---|---|
| Renders with | its own renderer (Skia) into a NativeActivity surface | the system WebView, driven by native Rust | the system WebView, UI compiled to WebAssembly, native Rust core behind IPC |
| Packaging | cargo-apk2 1.5.0 (no Gradle) | dx → generated Gradle project | tauri-cli → generated Gradle project (committed and editable) |
| NDK | r30 (prebuilt Skia needs it) | r29 | r30 |

## Measurements (HiBy M500)

| | Slint | Dioxus | Tauri + Leptos |
|---|---|---|---|
| APK size | 6.94 MB | **3.38 MB** | 6.02 MB |
| Native code (uncompressed) | 14.1 MB (compressed in the APK) | 3.3 MB | 4.4 MB (+ 235 KB wasm UI) |
| Android "first frame" (`am start -W`, median of 7) | 194 ms | 371 ms | 242 ms |
| **Content on screen** (screen recording, median of 5) | **348 ms** | 840 ms | 820 ms |
| First launch after install | 1.5 s | 3.1 s | (not separated) |
| **Memory, total PSS** incl. WebView renderer (isolated, median of 3 rounds) | **59 MB** | 209 MB | 216 MB |
| Scrolling 200 accounts: frames measured | 522 | 658 | 697 |
| … janky frames (> 1.5 vsync) | 1.9% | 1.5% | 1.4% |
| … dropped frames | 18 | 37 | 31 |
| … frame time p50 / p90 / p99 | 16.7 / 16.7 / 33.3 ms | 16.7 / 16.7 / 83.3 ms | 16.7 / 16.7 / 33.3 ms |

How: `measure.py` (size; `am start -W` after force-stop; `dumpsys meminfo` after 5 s idle,
median of three samples, plus any WebView sandboxed renderer processes that appear with
the app; SurfaceFlinger present timestamps of the app's layer during ten 600 ms finger
drags), `time_to_content.py` (screen recording: from the first frame that differs from
the home screen to the first frame whose content area matches the settled screen), and
`memory_pass.py` (every prototype stopped before each reading, apps alternated).

Notes:
- "First frame" flatters WebView apps: Android reports the activity's first frame before
  the page has rendered. "Content on screen" is the fair comparison.
- WebView memory depends on what else runs: with another WebView app alive, shared pages
  are split and both WebView prototypes read ~150 MB. Isolated, ~210 MB. Slint reads
  56–59 MB either way.
- All three scroll at a steady 60 fps in the median; Dioxus shows the longest stalls.

## Behaviour checked on the device

| | Slint | Dioxus | Tauri + Leptos |
|---|---|---|---|
| Codes correct (RFC 6238; checked against the laptop) | yes | yes | yes, after fixing my UI's refresh (Leptos effect didn't re-run; now timer-driven) |
| Follows system dark mode | yes, out of the box | after setting a DayNight theme in `Dioxus.toml` (`[android.application] theme`; dx's default is light-only) | yes, out of the box |
| Below the status bar | yes (`safe-area-insets`) | yes | only after removing `enableEdgeToEdge()` from the generated Kotlin activity: WebView 113 gives the page no insets (Android 15+ forces edge-to-edge, so M1 needs native insets) |
| Inline styles | n/a | work | blocked by my CSP (`style-src 'self'`); set through the DOM style API instead |
| Copy a code, marked sensitive (no clipboard preview) | **ours**: ~45 lines of Rust JNI, 2 `unsafe` calls; works, preview shows •••••• | not tried (the WebView's `navigator.clipboard` is wired, untested on device) | **plugin** `write_secret` (clipboard-manager 2.5): works, preview shows •••••• |
| Typing `otpauth://` with Gboard in Japanese mode | romaji gets converted | same (the `type="url"` hint doesn't stop it) | same |
| Paste a setup link | through Gboard's clipboard chip; Slint has no long-press paste menu | long-press didn't show a paste menu in my scripted test (to check by hand) | as Dioxus |

## Build experience (on a heavily loaded 8-thread laptop)

| | Slint | Dioxus | Tauri + Leptos |
|---|---|---|---|
| First release build | ~12 min | ~38 min (17 min of it Gradle's first run) | ~16 min + Gradle |
| Rebuild after a UI change | ~2–5 min | ~11 min (dx) + ~4 min (Gradle) | ~6 min (two halves) + Gradle |
| Extra tools | cargo-apk2 | dx (prebuilt), Gradle (generated) | tauri-cli, Trunk, wasm target, Gradle (generated) |
| Things that bit | cargo-apk2 generates no activity by default | `dx bundle` makes an AAB; release APK via Gradle; the asset pipeline pulls an image-codec stack (AVIF/TIFF/EXR) | wasm-opt needs the wasm feature section (no full strip on the UI); the core's symbols must be stripped (7.6 → 4.2 MB) |

## Accessibility

- Slint 1.19.1 on Android: no screen-reader support. The Android backend has no
  accessibility bridge (no accesskit, nothing for TalkBack); `uiautomator` sees only the
  window title. On desktop and iOS Slint goes through winit with accesskit; whether that
  reaches VoiceOver on iOS is unconfirmed.
- Dioxus and Tauri: the WebView's own accessibility (HTML semantics and the ARIA labels the
  prototypes already set) for TalkBack and VoiceOver. Chromium builds its accessibility
  tree only while a screen reader runs, so `uiautomator` saw nothing; a hands-on TalkBack
  check is still to do.

### Update: Slint's open Android accessibility series works (2026-11-29)

slint-ui/slint has an open seven-part series by fidderr adding Android accessibility
through AccessKit (`accesskit_android`): #15055 (1/7, merged 2026-11-19), #15056–#15058
and #14977 (scrolling, popups, modal, ids), #14976 (6/7, the Android adapter), #15059 (7/7,
the focus indicator). Built the Slint prototype against #15059's head
(`fidderr/slint@4cffa749dcabf2f119e3be62a9ff19f776ab5e75`, Slint 1.20.0-dev) with the
`accessibility` feature, on the M500:

- `uiautomator` now sees 49 elements instead of the window alone: the top-bar buttons,
  the countdown as a progress bar ("Codes change in 4 seconds"), and every account row as
  a focusable button with its full label ("Halite ID, user0@example.net, code 307 148").
- The APK grows by ~330 KB (7.27 MB).
- To fix in our markup: rows' inner texts are exposed too (a screen reader exploring by
  touch would read them again); hide them from the accessibility tree.
- Not tested: TalkBack itself (not installed on the M500), and parts 2–5 of the series.

iOS: AccessKit has a young iOS adapter (`accesskit_ios` 0.2, VoiceOver fixes in November
2026), but Slint doesn't use it yet (Slint runs on iOS through winit; the series is
Android only). Connecting them would be our contribution, testable only on macOS.

## iOS (from Linux)

Nothing here compiles for iOS on Linux, not even `cargo check` of the shared core: `ring`
(through halite-auth) compiles C/assembly and needs the iOS SDK (`SDKROOT`), which ships
only with Xcode. Same for all three stacks. Options:

- macOS + Xcode: the user's MacBook Pro 2018 (15", Intel; up to macOS Sequoia, so Xcode 26
  runs; later Xcode releases may need macOS Tahoe, which this model can't run). On Intel
  the simulator target is `x86_64-apple-ios`. All three stacks need Xcode for simulator
  and device builds (Slint: XcodeGen project; Dioxus: dx; Tauri: `tauri ios`, CocoaPods).
- GitHub macOS runners: release builds and App Store uploads.
- Linux (xtool-style): would need the iOS SDK extracted from Xcode, plus signing with the
  user's certificates. Whether that's acceptable under Apple's SDK licence is the user's
  decision; not attempted.

## Native features needed later (from the projects' docs and this test)

| | Slint | Dioxus | Tauri |
|---|---|---|---|
| Clipboard (sensitive) | own JNI (done, ~45 lines) / own Swift | own (JNI / objc2) | plugin `write_secret` |
| Biometrics | own: framework BiometricPrompt via JNI (needs Java callbacks: a small Java/Kotlin class and a Gradle build instead of cargo-apk2) | own, same | plugin `biometric` (prompt + `biometric_cipher`; key binding to Keystore unverified) |
| Secure storage (Keystore / Keychain) | own | own | no official plugin (Stronghold is a password vault file); own Kotlin/Swift plugin |
| QR scanning | own: NDK camera + a Rust QR decoder | own | plugin `barcode-scanner` |
| Push (FCM / APNs) | own: FCM needs a Java/Kotlin service class | own, same | no official plugin; own plugin (Kotlin/Swift) |

Every stack needs some Kotlin/Swift for biometrics callbacks and push; Tauri gives that
code a structure (plugins with permissions) and ships most of M1 ready-made.

## Recommendation

**Tauri + Leptos.** It is the only stack that is accessible on both platforms today, ships
most of M1 as official plugins (biometric prompt, QR scanning, a sensitive clipboard,
local notifications), keeps secrets in the native Rust core with a capability-checked
boundary to the page, and stays Rust on both halves. The price, on this entry-level
device: content in ~0.8 s instead of ~0.35 s, ~210 MB instead of ~60 MB, two build
halves plus Gradle, and old-WebView quirks (no safe-area insets on WebView 113).

Slint is the better engine (2.4× faster to content, a quarter of the memory, the
simplest build) and would be the pick if Android accessibility weren't a requirement or
once Slint ships it; every native feature would be ours to write. Dioxus performs like
Tauri without its plugin ecosystem; its advantages (smallest APK, one codebase, no IPC)
don't outweigh that.
