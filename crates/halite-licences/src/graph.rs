//! What actually ships: the crates linked into the app's library, from `cargo metadata`.
//!
//! The walk starts at the library the apps load and follows only normal dependencies, for the
//! platforms the apps run on (`--filter-platform`). It leaves out:
//! - dev-dependencies (tests only) and build-dependencies (they run on the build machine);
//! - the dependencies of proc-macro crates: a proc-macro runs in the compiler. The proc-macro
//!   itself is kept, because the code it writes into the app can come from its own source;
//! - our own crates (the workspace, and our git repositories): they're the app, not notices.
//!   Their dependencies are still walked.
//!
//! `cargo metadata`'s graph also holds optional dependencies that no enabled feature turns on
//! (UniFFI's bindings generator, behind a feature only the generator binary uses). So the walk
//! is intersected with `cargo tree -e normal`, which resolves features the way the build does:
//! a crate is listed only if the build really compiles it into the library.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

/// A crate that ships, as cargo describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The crate's name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// `license` from its Cargo.toml (an SPDX expression), if any.
    pub license: Option<String>,
    /// `license-file` from its Cargo.toml, resolved against the crate's directory.
    pub license_file: Option<PathBuf>,
    /// `authors`.
    pub authors: Vec<String>,
    /// `repository`, or `homepage` when there's no repository.
    pub repository: Option<String>,
    /// Where it came from: `registry+https://…`, `git+https://…`.
    pub source: Option<String>,
    /// The directory holding its Cargo.toml (and its licence files).
    pub dir: PathBuf,
}

impl Package {
    /// Where its exact source can be read: crates.io for registry crates, else the repository.
    #[must_use]
    pub fn source_url(&self) -> Option<String> {
        match &self.source {
            Some(s)
                if s.starts_with("registry+https://github.com/rust-lang/crates.io-index")
                    || s.starts_with("sparse+https://index.crates.io/") =>
            {
                Some(format!("https://crates.io/crates/{}/{}", self.name, self.version))
            }
            Some(s) if s.starts_with("git+") => Some(s.trim_start_matches("git+").to_string()),
            _ => self.repository.clone(),
        }
    }
}

/// What to leave out as our own code, besides the workspace.
#[derive(Debug, Clone)]
pub struct Ours {
    /// Sources starting with any of these are ours (`git+https://github.com/ensui-dev/`).
    pub source_prefixes: Vec<String>,
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(ToString::to_string)
}

/// The `(name, version)` pairs in `cargo tree --prefix none -f {p}` output.
#[must_use]
pub fn built(cargo_tree: &str) -> BTreeSet<(String, String)> {
    cargo_tree
        .lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let name = words.next()?;
            let version = words.next()?.strip_prefix('v')?;
            Some((name.to_string(), version.to_string()))
        })
        .collect()
}

/// The crates that ship in `root`, from one or more `cargo metadata` outputs (one per
/// target platform; the result is their union), sorted by name and version. With `built`
/// (from [`built`], for the same platforms), only crates the build really compiles are kept.
///
/// # Errors
/// When the metadata doesn't have the expected shape, or `root` isn't in the workspace.
pub fn shipped(
    metadata: &[Value],
    root: &str,
    ours: &Ours,
    built: Option<&BTreeSet<(String, String)>>,
) -> Result<Vec<Package>, String> {
    let mut found: BTreeMap<(String, String), Package> = BTreeMap::new();
    for m in metadata {
        for p in shipped_one(m, root, ours)? {
            let key = (p.name.clone(), p.version.clone());
            if built.is_none_or(|b| b.contains(&key)) {
                found.entry(key).or_insert(p);
            }
        }
    }
    Ok(found.into_values().collect())
}

fn shipped_one(m: &Value, root: &str, ours: &Ours) -> Result<Vec<Package>, String> {
    let packages = m.get("packages").and_then(Value::as_array).ok_or("cargo metadata: no packages")?;
    let by_id: BTreeMap<&str, &Value> =
        packages.iter().filter_map(|p| Some((p.get("id")?.as_str()?, p))).collect();
    let members: BTreeSet<&str> = m
        .get("workspace_members")
        .and_then(Value::as_array)
        .ok_or("cargo metadata: no workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let nodes: BTreeMap<&str, &Value> = m
        .get("resolve")
        .and_then(|r| r.get("nodes"))
        .and_then(Value::as_array)
        .ok_or("cargo metadata: no resolve graph (was it run with --no-deps?)")?
        .iter()
        .filter_map(|n| Some((n.get("id")?.as_str()?, n)))
        .collect();

    let start = members
        .iter()
        .copied()
        .find(|id| by_id.get(id).and_then(|p| p.get("name")).and_then(Value::as_str) == Some(root))
        .ok_or_else(|| format!("{root} isn't a workspace member"))?;

    let is_proc_macro = |p: &Value| {
        p.get("targets").and_then(Value::as_array).is_some_and(|ts| {
            ts.iter().any(|t| {
                t.get("kind").and_then(Value::as_array).is_some_and(|k| k.iter().any(|k| k == "proc-macro"))
            })
        })
    };
    let is_ours = |id: &str, p: &Value| {
        members.contains(id)
            || str_of(p, "source").is_some_and(|s| ours.source_prefixes.iter().any(|o| s.starts_with(o)))
    };

    let mut seen: BTreeSet<&str> = BTreeSet::from([start]);
    let mut queue: VecDeque<&str> = VecDeque::from([start]);
    let mut out = Vec::new();
    while let Some(id) = queue.pop_front() {
        let p = by_id.get(id).ok_or_else(|| format!("cargo metadata: {id} isn't in packages"))?;
        if !is_ours(id, p) {
            out.push(package(p)?);
        }
        if id != start && is_proc_macro(p) {
            continue; // it runs in the compiler: its own dependencies don't ship
        }
        let node = nodes.get(id).ok_or_else(|| format!("cargo metadata: {id} isn't in the resolve graph"))?;
        for dep in node.get("deps").and_then(Value::as_array).into_iter().flatten() {
            // `kind` is null for normal dependencies, "dev" or "build" otherwise.
            let normal = dep
                .get("dep_kinds")
                .and_then(Value::as_array)
                .is_some_and(|ks| ks.iter().any(|k| k.get("kind").is_none_or(Value::is_null)));
            let Some(dep_id) = dep.get("pkg").and_then(Value::as_str) else { continue };
            if normal && seen.insert(dep_id) {
                queue.push_back(dep_id);
            }
        }
    }
    Ok(out)
}

fn package(p: &Value) -> Result<Package, String> {
    let name = str_of(p, "name").ok_or("cargo metadata: a package without a name")?;
    let manifest =
        str_of(p, "manifest_path").ok_or_else(|| format!("cargo metadata: {name} has no manifest_path"))?;
    let dir = PathBuf::from(manifest)
        .parent()
        .map(PathBuf::from)
        .ok_or_else(|| format!("{name}: odd manifest_path"))?;
    Ok(Package {
        version: str_of(p, "version").unwrap_or_default(),
        license: str_of(p, "license"),
        license_file: str_of(p, "license_file").map(|f| dir.join(f)),
        authors: p
            .get("authors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect(),
        repository: str_of(p, "repository").or_else(|| str_of(p, "homepage")),
        source: str_of(p, "source"),
        name,
        dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pkg(name: &str, kind: &str, source: Option<&str>) -> Value {
        json!({
            "id": format!("{name} 1.0.0"), "name": name, "version": "1.0.0", "license": "MIT",
            "authors": ["A <a@example.net>"], "source": source,
            "manifest_path": format!("/r/{name}/Cargo.toml"),
            "targets": [{ "kind": [kind] }],
        })
    }

    fn dep(name: &str, kind: Option<&str>) -> Value {
        json!({ "name": name, "pkg": format!("{name} 1.0.0"), "dep_kinds": [{ "kind": kind, "target": null }] })
    }

    fn metadata() -> Value {
        let reg = Some("registry+https://github.com/rust-lang/crates.io-index");
        json!({
            "workspace_members": ["ffi 1.0.0", "core 1.0.0"],
            "packages": [
                pkg("ffi", "cdylib", None), pkg("core", "lib", None),
                pkg("ours-git", "lib", Some("git+https://github.com/ensui-dev/halite-common?rev=1#1")),
                pkg("serde", "lib", reg), pkg("derive", "proc-macro", reg), pkg("syn", "lib", reg),
                pkg("tempfile", "lib", reg), pkg("cc", "lib", reg), pkg("via-ours", "lib", reg),
            ],
            "resolve": { "nodes": [
                { "id": "ffi 1.0.0", "deps": [dep("core", None), dep("tempfile", Some("dev")), dep("cc", Some("build"))] },
                { "id": "core 1.0.0", "deps": [dep("serde", None), dep("derive", None), dep("ours-git", None)] },
                { "id": "ours-git 1.0.0", "deps": [dep("via-ours", None)] },
                { "id": "serde 1.0.0", "deps": [] },
                { "id": "derive 1.0.0", "deps": [dep("syn", None)] },
                { "id": "syn 1.0.0", "deps": [] }, { "id": "tempfile 1.0.0", "deps": [] },
                { "id": "cc 1.0.0", "deps": [] }, { "id": "via-ours 1.0.0", "deps": [] },
            ]},
        })
    }

    fn ours() -> Ours {
        Ours { source_prefixes: vec!["git+https://github.com/ensui-dev/".into()] }
    }

    #[test]
    fn only_what_is_linked_into_the_library() {
        let names: Vec<String> =
            shipped(&[metadata()], "ffi", &ours(), None).unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["derive", "serde", "via-ours"]);
        // derive: a proc-macro is kept, its dependency (syn) isn't; tempfile (dev) and cc
        // (build) don't ship; ffi, core and ours-git are ours, but via-ours (behind ours-git) ships.
    }

    #[test]
    fn several_platforms_are_merged() {
        let mut other = metadata();
        other["resolve"]["nodes"][0]["deps"].as_array_mut().unwrap().push(dep("cc", None)); // a platform where cc is linked
        let names: Vec<String> = shipped(&[metadata(), other], "ffi", &ours(), None)
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["cc", "derive", "serde", "via-ours"]);
    }

    #[test]
    fn where_to_read_the_source() {
        let p = shipped(&[metadata()], "ffi", &ours(), None)
            .unwrap()
            .into_iter()
            .find(|p| p.name == "serde")
            .unwrap();
        assert_eq!(p.source_url().as_deref(), Some("https://crates.io/crates/serde/1.0.0"));
        assert_eq!(p.dir, PathBuf::from("/r/serde"));
    }

    #[test]
    fn only_what_the_build_compiles() {
        let tree = "ffi v1.0.0 (/r/ffi)\nserde v1.0.0\nderive v1.0.0 (proc-macro)\nserde v1.0.0 (*)\n";
        let b = built(tree);
        assert!(b.contains(&("derive".to_string(), "1.0.0".to_string())));
        let names: Vec<String> =
            shipped(&[metadata()], "ffi", &ours(), Some(&b)).unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(
            names,
            ["derive", "serde"],
            "via-ours is in the graph but not built (an optional dependency)"
        );
    }

    #[test]
    fn an_unknown_root_is_an_error() {
        assert!(shipped(&[metadata()], "nope", &ours(), None).is_err());
    }
}
