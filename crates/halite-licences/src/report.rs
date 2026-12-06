//! The notices file the apps read: crates grouped by project, each licence text stored once.
//!
//! Format 1, shared with the Android and Apple generators, so the apps read one shape:
//!
//! ```json
//! { "format": 1, "kind": "rust",
//!   "groups": [ { "name": "uniffi", "licence": "MPL-2.0", "url": "https://github.com/mozilla/uniffi-rs",
//!                 "packages": [ { "name": "uniffi_core", "version": "0.33.0", "licence": "MPL-2.0",
//!                                 "source": "https://crates.io/crates/uniffi_core/0.33.0" } ],
//!                 "texts": ["3f2a…"], "notes": ["…"] } ],
//!   "texts": { "3f2a…": "Mozilla Public License Version 2.0…" } }
//! ```
//!
//! Groups are sorted by name, ignoring case; the output is the same for the same inputs, so
//! builds are reproducible and a change in it is a change in what ships.

use crate::graph::Package;
use crate::policy::Policy;
use crate::spdx;
use crate::texts;
use ring::digest;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// One crate, checked.
#[derive(Debug)]
struct Checked {
    package: Package,
    licence: String,
    /// The licence with operands in a fixed order, to tell same from different.
    normalised: String,
    texts: Vec<String>,
    notes: Vec<String>,
}

/// The report, or every problem found (all of them, not only the first).
///
/// # Errors
/// A crate with no licence, one that isn't an SPDX expression, one the policy doesn't allow,
/// or one whose licence text can't be found.
pub fn build(kind: &str, packages: Vec<Package>, policy: &Policy) -> Result<Value, Vec<String>> {
    let mut problems = Vec::new();
    let mut store: BTreeMap<String, String> = BTreeMap::new();
    let mut checked = Vec::new();
    for p in packages {
        let Some(raw) = p.license.clone() else {
            problems.push(format!("{} {}: no `license` in its Cargo.toml", p.name, p.version));
            continue;
        };
        let expr = match spdx::parse(&raw) {
            Ok(e) => e,
            Err(e) => {
                problems.push(format!("{} {}: {e}", p.name, p.version));
                continue;
            }
        };
        if !policy.allows(&p.name, &expr) {
            problems.push(format!("{} {}: {expr} isn't allowed by deny.toml", p.name, p.version));
        }
        let found = texts::for_package(&p, &expr);
        problems.extend(found.problems);
        let ids = found
            .texts
            .into_iter()
            .map(|t| {
                let id = text_id(&t.body);
                store.entry(id.clone()).or_insert(t.body);
                id
            })
            .collect();
        checked.push(Checked {
            licence: expr.to_string(),
            normalised: expr.normalised().to_string(),
            texts: ids,
            notes: found.notes,
            package: p,
        });
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    let mut groups: BTreeMap<String, Vec<Checked>> = BTreeMap::new();
    for c in checked {
        let key = c
            .package
            .repository
            .as_deref()
            .map_or_else(|| format!("crate:{}", c.package.name), normalise_url);
        groups.entry(key).or_default().push(c);
    }
    let mut out: Vec<Value> = groups.into_iter().map(|(key, members)| group(&key, members)).collect();
    out.sort_by_key(|g| g["name"].as_str().unwrap_or_default().to_lowercase());
    Ok(json!({ "format": 1, "kind": kind, "groups": out, "texts": store }))
}

fn text_id(body: &str) -> String {
    let d = digest::digest(&digest::SHA256, body.as_bytes());
    d.as_ref().iter().take(12).fold(String::new(), |mut s, b| {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// `https://github.com/a/b.git/` and `http://GitHub.com/a/b` are the same project.
fn normalise_url(url: &str) -> String {
    let u = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let u = u.strip_prefix("http://").map_or_else(|| u.to_string(), |rest| format!("https://{rest}"));
    match u.strip_prefix("https://").and_then(|rest| rest.split_once('/')) {
        Some((host, path)) => {
            // github.com/org/repo/tree/main/crates/x → github.com/org/repo
            let path: Vec<&str> = path.split('/').collect();
            let keep = if host.eq_ignore_ascii_case("github.com") || host.eq_ignore_ascii_case("gitlab.com") {
                2.min(path.len())
            } else {
                path.len()
            };
            format!("https://{}/{}", host.to_ascii_lowercase(), path[..keep].join("/"))
        }
        None => u,
    }
}

fn group(key: &str, mut members: Vec<Checked>) -> Value {
    members.sort_by(|a, b| {
        (a.package.name.as_str(), a.package.version.as_str())
            .cmp(&(b.package.name.as_str(), b.package.version.as_str()))
    });
    let repo_name = key.rsplit('/').next().unwrap_or_default().to_string();
    // The crate named like its repository, else the project ("RustCrypto/utils"), else the
    // shortest crate name.
    let project = key
        .strip_prefix("https://")
        .and_then(|r| r.split_once('/'))
        .map(|(_, path)| path.to_string())
        .filter(|p| p.contains('/'));
    let name = members
        .iter()
        .map(|m| m.package.name.clone())
        .find(|n| {
            *n == repo_name || n.replace('_', "-") == repo_name.trim_end_matches("-rs").replace('_', "-")
        })
        .or(if members.len() > 1 { project } else { None })
        .unwrap_or_else(|| {
            members
                .iter()
                .map(|m| m.package.name.clone())
                .min_by_key(|n| (n.len(), n.clone()))
                .unwrap_or_default()
        });
    // One entry per distinct licence, however each crate orders it.
    let mut licences: Vec<(String, String)> =
        members.iter().map(|m| (m.normalised.clone(), m.licence.clone())).collect();
    licences.sort();
    licences.dedup_by(|a, b| a.0 == b.0);
    let licences: Vec<String> = licences.into_iter().map(|(_, shown)| shown).collect();
    let mut text_ids: Vec<String> = Vec::new();
    // Each note once, naming the crates it's about unless it's about all of them.
    let mut by_note: Vec<(String, Vec<String>)> = Vec::new();
    for m in &members {
        for t in &m.texts {
            if !text_ids.contains(t) {
                text_ids.push(t.clone());
            }
        }
        for n in &m.notes {
            match by_note.iter_mut().find(|(note, _)| note == n) {
                Some((_, crates)) => crates.push(m.package.name.clone()),
                None => by_note.push((n.clone(), vec![m.package.name.clone()])),
            }
        }
    }
    let notes: Vec<String> = by_note
        .into_iter()
        .map(|(note, mut crates)| {
            crates.dedup();
            if crates.len() == members.len() { note } else { format!("{}: {note}", crates.join(", ")) }
        })
        .collect();
    let url = if key.starts_with("crate:") { members[0].package.source_url() } else { Some(key.to_string()) };
    json!({
        "name": name,
        "licence": licences.join("; "),
        "url": url,
        "packages": members.iter().map(|m| json!({
            "name": m.package.name, "version": m.package.version, "licence": m.licence, "source": m.package.source_url(),
        })).collect::<Vec<_>>(),
        "texts": text_ids,
        "notes": notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn p(name: &str, licence: Option<&str>, repo: Option<&str>) -> Package {
        Package {
            name: name.into(),
            version: "1.0.0".into(),
            license: licence.map(Into::into),
            license_file: None,
            authors: vec![],
            repository: repo.map(Into::into),
            source: Some("registry+https://github.com/rust-lang/crates.io-index".into()),
            dir: PathBuf::from("/nonexistent"),
        }
    }

    fn policy() -> Policy {
        Policy::new(&["MIT", "Apache-2.0"], &[("special", &["MPL-2.0"])])
    }

    #[test]
    fn groups_crates_by_project_and_stores_each_text_once() {
        let r = build(
            "rust",
            vec![
                p("uniffi_core", Some("MPL-2.0"), Some("https://github.com/mozilla/uniffi-rs")),
                p("zeta", Some("MIT"), None),
                p("uniffi", Some("MPL-2.0"), Some("https://github.com/mozilla/uniffi-rs.git/")),
                p("alpha", Some("MIT/Apache-2.0"), Some("http://GitHub.com/x/alpha/tree/main/crates/alpha")),
            ],
            &Policy::new(&["MIT", "Apache-2.0", "MPL-2.0"], &[]),
        )
        .unwrap();
        let names: Vec<&str> =
            r["groups"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["alpha", "uniffi", "zeta"]);
        assert_eq!(r["groups"][0]["packages"][0]["licence"], "MIT OR Apache-2.0");
        let uniffi = &r["groups"][1];
        assert_eq!(uniffi["packages"].as_array().unwrap().len(), 2);
        assert_eq!(uniffi["url"], "https://github.com/mozilla/uniffi-rs");
        assert_eq!(r["groups"][0]["licence"], "MIT OR Apache-2.0", "canonical form");
        assert_eq!(r["groups"][0]["url"], "https://github.com/x/alpha");
        assert_eq!(r["groups"][2]["url"], "https://crates.io/crates/zeta/1.0.0", "no repository: crates.io");
        // MIT appears for alpha and zeta with different authors lines, MPL once for both uniffi crates.
        assert_eq!(uniffi["texts"].as_array().unwrap().len(), 1);
        assert_eq!(uniffi["notes"].as_array().unwrap().len(), 1, "the same note for both crates, once");
        assert!(!uniffi["notes"][0].as_str().unwrap().starts_with("uniffi"), "about all of them: no names");
        assert_eq!(r["texts"].as_object().unwrap().len(), 4); // MIT×2 (different copyright lines), Apache, MPL
    }

    #[test]
    fn one_licence_written_two_ways_is_one_licence() {
        let r = build(
            "rust",
            vec![
                p("cmov", Some("Apache-2.0 OR MIT"), Some("https://github.com/RustCrypto/utils")),
                p("cpufeatures", Some("MIT OR Apache-2.0"), Some("https://github.com/RustCrypto/utils")),
            ],
            &policy(),
        )
        .unwrap();
        assert_eq!(r["groups"][0]["licence"], "Apache-2.0 OR MIT");
        assert_eq!(
            r["groups"][0]["name"], "RustCrypto/utils",
            "no crate is named like the repository: the project's name"
        );
    }

    #[test]
    fn reports_every_problem() {
        let e = build(
            "rust",
            vec![
                p("none", None, None),
                p("bad", Some("MIT OR"), None),
                p("gpl", Some("GPL-3.0-only"), None),
                p("special", Some("MPL-2.0"), None),
            ],
            &policy(),
        )
        .unwrap_err();
        assert_eq!(e.len(), 4, "{e:#?}"); // no licence; not an expression; GPL not allowed and no GPL text
        assert!(e.iter().any(|x| x.contains("gpl") && x.contains("isn't allowed")));
        assert!(!e.iter().any(|x| x.starts_with("special")), "an exception for that crate");
    }

    #[test]
    fn the_same_input_gives_the_same_output() {
        let a = build("rust", vec![p("b", Some("MIT"), None), p("a", Some("MIT"), None)], &policy()).unwrap();
        let b = build("rust", vec![p("a", Some("MIT"), None), p("b", Some("MIT"), None)], &policy()).unwrap();
        assert_eq!(serde_json::to_string(&a).unwrap(), serde_json::to_string(&b).unwrap());
    }
}
