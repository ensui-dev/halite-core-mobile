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

## iOS

See the iOS section of the comparison (Linux can compile-check only; simulator and device
builds need macOS + Xcode).
