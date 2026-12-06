//! The notices for this workspace's own library, from the real `cargo metadata`.

use halite_licences::graph::{self, Ours};
use halite_licences::policy::Policy;
use halite_licences::report;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

fn metadata(target: &str) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let o = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args(["metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", target])
        .output()
        .expect("cargo metadata runs");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn tree(target: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let o = Command::new(env!("CARGO"))
        .current_dir(&root)
        .args([
            "tree",
            "--locked",
            "--offline",
            "-p",
            "halite-mobile-ffi",
            "-e",
            "normal",
            "--target",
            target,
            "--prefix",
            "none",
            "-f",
            "{p}",
            "--charset",
            "ascii",
        ])
        .output()
        .expect("cargo tree runs");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

fn android() -> Value {
    let targets = ["aarch64-linux-android", "x86_64-linux-android"];
    let mut built = std::collections::BTreeSet::new();
    for t in targets {
        built.extend(graph::built(&tree(t)));
    }
    let packages = graph::shipped(
        &targets.map(metadata),
        "halite-mobile-ffi",
        &Ours { source_prefixes: vec!["git+https://github.com/ensui-dev/".into()] },
        Some(&built),
    )
    .unwrap();
    let policy = Policy::from_deny_toml(include_str!("../../../deny.toml")).unwrap();
    report::build("rust", packages, &policy).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn group<'a>(r: &'a Value, name: &str) -> &'a Value {
    r["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == name)
        .unwrap_or_else(|| panic!("no group {name}"))
}

fn packages(r: &Value) -> Vec<String> {
    r["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| {
            g["packages"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string())
        })
        .collect()
}

#[test]
fn the_android_library_accounts_for_every_crate() {
    let r = android();
    let names = packages(&r);
    assert!(names.contains(&"ring".to_string()));
    assert!(names.contains(&"uniffi_core".to_string()));
    assert!(names.contains(&"tempfile".to_string()), "halite-mobile writes files atomically with it");
    // Ours, test-only (qrcode), build-only, and UniFFI's bindings generator (an optional
    // dependency in cargo metadata's graph that the library's build never turns on).
    for not_shipped in [
        "halite-mobile",
        "halite-mobile-ffi",
        "halite-auth",
        "halite-licences",
        "qrcode",
        "uniffi_bindgen",
        "askama",
        "goblin",
        "glob",
    ] {
        assert!(!names.contains(&not_shipped.to_string()), "{not_shipped} doesn't ship in the library");
    }
}

#[test]
fn ring_carries_its_boringssl_notices() {
    let r = android();
    let ring = group(&r, "ring");
    let texts: Vec<&str> = ring["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| r["texts"][t.as_str().unwrap()].as_str().unwrap())
        .collect();
    assert!(
        texts.iter().any(|t| t.contains("BoringSSL") || t.contains("OpenSSL")),
        "ring's bundled-code notices are kept"
    );
}

#[test]
fn uniffi_has_no_licence_file_so_the_standard_mpl_text_is_shown() {
    let r = android();
    let u = group(&r, "uniffi");
    let core = u["packages"].as_array().unwrap().iter().find(|p| p["name"] == "uniffi_core").unwrap();
    assert_eq!(core["licence"], "MPL-2.0");
    assert!(u["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("standard MPL-2.0")));
    let texts: Vec<&str> = u["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| r["texts"][t.as_str().unwrap()].as_str().unwrap())
        .collect();
    assert!(texts.iter().any(|t| t.starts_with("Mozilla Public License")));
}
