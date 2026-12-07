//! `halite-licences`: writes the notices file for the Rust code an app ships.
//!
//! ```text
//! halite-licences --root halite-mobile-ffi --target aarch64-linux-android --target x86_64-linux-android --out licences-rust.json
//! ```
//!
//! Run from the workspace. Exits 1, listing every problem, when a crate's licence is missing,
//! isn't allowed by deny.toml, or has no text.

use halite_licences::graph::{self, Ours};
use halite_licences::policy::Policy;
use halite_licences::report;
use std::process::{Command, ExitCode};

const USAGE: &str =
    "usage: halite-licences --root <crate> --target <triple>... --out <file> [--policy deny.toml]";

fn main() -> ExitCode {
    match run() {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(problems) => {
            eprintln!("halite-licences: the notices can't be written:");
            for p in problems {
                eprintln!("  - {p}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<String, Vec<String>> {
    let mut root = None;
    let mut targets = Vec::new();
    let mut out = None;
    let mut policy_path = String::from("deny.toml");
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| vec![format!("{a} needs a value. {USAGE}")]);
        match a.as_str() {
            "--root" => root = Some(value()?),
            "--target" => targets.push(value()?),
            "--out" => out = Some(value()?),
            "--policy" => policy_path = value()?,
            _ => return Err(vec![format!("unknown argument {a}. {USAGE}")]),
        }
    }
    let (Some(root), Some(out)) = (root, out) else { return Err(vec![USAGE.into()]) };
    if targets.is_empty() {
        return Err(vec![format!("at least one --target. {USAGE}")]);
    }

    let policy_text =
        std::fs::read_to_string(&policy_path).map_err(|e| vec![format!("{policy_path}: {e}")])?;
    let policy = Policy::from_deny_toml(&policy_text).map_err(|e| vec![e])?;

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut metadata = Vec::new();
    let mut built = std::collections::BTreeSet::new();
    for t in &targets {
        let o = Command::new(&cargo)
            .args([
                "tree",
                "--locked",
                "-p",
                &root,
                // Proc-macros and what they use run in the compiler, not in the app.
                "-e",
                "normal,no-proc-macro",
                "--target",
                t,
                "--prefix",
                "none",
                "-f",
                "{p}",
                "--charset",
                "ascii",
            ])
            .output()
            .map_err(|e| vec![format!("cargo tree: {e}")])?;
        if !o.status.success() {
            return Err(vec![format!(
                "cargo tree --target {t}: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            )]);
        }
        built.extend(graph::built(&String::from_utf8_lossy(&o.stdout)));
        let o = Command::new(&cargo)
            .args(["metadata", "--format-version", "1", "--locked", "--filter-platform", t])
            .output()
            .map_err(|e| vec![format!("cargo metadata: {e}")])?;
        if !o.status.success() {
            return Err(vec![format!(
                "cargo metadata --filter-platform {t}: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            )]);
        }
        metadata.push(
            serde_json::from_slice(&o.stdout).map_err(|e| vec![format!("cargo metadata output: {e}")])?,
        );
    }

    let ours = Ours { source_prefixes: vec!["git+https://github.com/ensui-dev/".into()] };
    let packages = graph::shipped(&metadata, &root, &ours, Some(&built)).map_err(|e| vec![e])?;
    let count = packages.len();
    let report = report::build("rust", packages, &policy)?;
    let groups = report["groups"].as_array().map_or(0, Vec::len);
    let texts = report["texts"].as_object().map_or(0, serde_json::Map::len);
    let mut json = serde_json::to_string_pretty(&report).map_err(|e| vec![e.to_string()])?;
    json.push('\n');
    if let Some(dir) = std::path::Path::new(&out).parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| vec![format!("{}: {e}", dir.display())])?;
    }
    std::fs::write(&out, json).map_err(|e| vec![format!("{out}: {e}")])?;
    Ok(format!("{out}: {count} crates in {groups} groups, {texts} licence texts ({})", targets.join(", ")))
}
