//! Which licences may ship: the `[licenses]` table of the repository's `deny.toml`, the same
//! policy cargo-deny checks, so there is one list.

use crate::spdx::Expr;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The allowed licences, and the extra ones allowed for named crates only.
#[derive(Debug, Default)]
pub struct Policy {
    allow: Vec<String>,
    exceptions: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct DenyToml {
    licenses: Licenses,
}

#[derive(Deserialize)]
struct Licenses {
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    exceptions: Vec<Exception>,
}

#[derive(Deserialize)]
struct Exception {
    name: String,
    allow: Vec<String>,
}

impl Policy {
    /// Reads the `[licenses]` table of a `deny.toml`.
    ///
    /// # Errors
    /// When it isn't TOML or has no `[licenses]` table.
    pub fn from_deny_toml(text: &str) -> Result<Self, String> {
        let d: DenyToml = toml::from_str(text).map_err(|e| format!("deny.toml: {e}"))?;
        let mut exceptions: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for e in d.licenses.exceptions {
            exceptions.entry(e.name).or_default().extend(e.allow);
        }
        Ok(Self { allow: d.licenses.allow, exceptions })
    }

    /// A policy from lists (tests).
    #[must_use]
    pub fn new(allow: &[&str], exceptions: &[(&str, &[&str])]) -> Self {
        Self {
            allow: allow.iter().map(ToString::to_string).collect(),
            exceptions: exceptions
                .iter()
                .map(|(n, a)| ((*n).to_string(), a.iter().map(ToString::to_string).collect()))
                .collect(),
        }
    }

    /// Whether `krate` may ship under `licence`.
    #[must_use]
    pub fn allows(&self, krate: &str, licence: &Expr) -> bool {
        let extra = self.exceptions.get(krate);
        licence.satisfied_by(&|l| self.allow.iter().chain(extra.into_iter().flatten()).any(|a| a == l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spdx::parse;

    #[test]
    fn reads_the_repositorys_deny_toml() {
        let p = Policy::from_deny_toml(include_str!("../../../deny.toml")).unwrap();
        assert!(p.allows("anything", &parse("MIT OR Apache-2.0").unwrap()));
        assert!(p.allows("uniffi_core", &parse("MPL-2.0").unwrap()), "an exception for that crate");
        assert!(!p.allows("some-other-crate", &parse("MPL-2.0").unwrap()), "only for that crate");
        assert!(!p.allows("anything", &parse("GPL-3.0-only").unwrap()));
    }
}
