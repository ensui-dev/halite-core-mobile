# Halite app

The Halite suite on your phone (Android and iOS), written fully in Rust: an authenticator
for two-factor codes, a dashboard for the suite's apps, and a management tool, designed for
phones first.

**Status: Phase 0, prototypes.** The same small authenticator is built twice, once with
[Slint](https://slint.dev) and once with [Dioxus](https://dioxuslabs.com), to choose the UI
stack before M1.

| Path | What |
|---|---|
| `crates/halite-app-core` | Platform-independent core every UI shares: accounts, `otpauth://` import, codes (TOTP from `halite-auth`). |
| `prototypes/slint` | The Slint prototype (own workspace). |
| `prototypes/dioxus` | The Dioxus prototype (own workspace). |

```sh
cargo test --workspace      # the core
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check advisories bans licenses sources
```

Milestones: M1 encrypted TOTP vault with biometrics; M2 sign-in through Halite ID and the
suite dashboard; M3 push notifications (APNs/FCM).
