//! The open-source notices for the Rust code in the Halite apps.
//!
//! Run at build time (scripts/build-android.sh, scripts/build-apple.sh, the release workflow):
//! it reads `cargo metadata` for the platforms an app runs on, keeps the crates actually linked
//! into the library the app loads, checks each crate's licence against `deny.toml`, collects
//! the crate's own licence and NOTICE files (standard SPDX texts where a package has none), and
//! writes one JSON file the apps show in Settings → About → Licences. Anything it can't account
//! for stops the build: a notice can't be quietly missing.

pub mod graph;
pub mod policy;
pub mod report;
pub mod spdx;
pub mod texts;
