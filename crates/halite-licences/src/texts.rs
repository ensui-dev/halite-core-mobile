//! A crate's licence texts: the files it ships, checked against what its `license` says, with
//! SPDX's standard text for any licence the package has no file for.
//!
//! - Licence files are found at the crate's root (`LICENSE`, `LICENSE-MIT`, `LICENCE.md`,
//!   `COPYING`, `NOTICE`, `COPYRIGHT`, `UNLICENSE`, any case), in its `license-file`, and in
//!   folders of code it bundles from elsewhere (`third_party/`, `vendor/`, `deps/`, up to three
//!   levels down), whose own notices travel with that code.
//! - NOTICE files are always kept: Apache-2.0 requires passing them on.
//! - Each file is recognised by its wording, so a licence the expression names but no file
//!   carries gets the standard text. For licences whose text starts with a copyright line
//!   (MIT, BSD, ISC), that line names the crate's authors, since the notice must be kept.

use crate::graph::Package;
use crate::spdx::Expr;
use std::fs;
use std::path::{Path, PathBuf};

/// One licence text to show, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// The text, with `\n` line ends and no trailing blank lines.
    pub body: String,
    /// The file it came from, relative to the crate, or `None` for a standard text.
    pub file: Option<String>,
}

/// The standard texts, from SPDX's licence list (`licences/texts/`).
const STANDARD: &[(&str, &str)] = &[
    ("0BSD", include_str!("../../../licences/texts/0BSD.txt")),
    ("Apache-2.0", include_str!("../../../licences/texts/Apache-2.0.txt")),
    ("BSD-2-Clause", include_str!("../../../licences/texts/BSD-2-Clause.txt")),
    ("BSD-3-Clause", include_str!("../../../licences/texts/BSD-3-Clause.txt")),
    ("BSL-1.0", include_str!("../../../licences/texts/BSL-1.0.txt")),
    ("CC0-1.0", include_str!("../../../licences/texts/CC0-1.0.txt")),
    ("CDLA-Permissive-2.0", include_str!("../../../licences/texts/CDLA-Permissive-2.0.txt")),
    ("ISC", include_str!("../../../licences/texts/ISC.txt")),
    ("LLVM-exception", include_str!("../../../licences/texts/LLVM-exception.txt")),
    ("MIT", include_str!("../../../licences/texts/MIT.txt")),
    ("MPL-2.0", include_str!("../../../licences/texts/MPL-2.0.txt")),
    ("Unicode-3.0", include_str!("../../../licences/texts/Unicode-3.0.txt")),
    ("Unlicense", include_str!("../../../licences/texts/Unlicense.txt")),
    ("Zlib", include_str!("../../../licences/texts/Zlib.txt")),
];

/// Licences whose standard text has a copyright line to fill in.
const HAS_COPYRIGHT_LINE: &[&str] = &["MIT", "BSD-2-Clause", "BSD-3-Clause", "ISC"];

const BUNDLED_DIRS: &[&str] = &["third_party", "third-party", "thirdparty", "vendor", "vendored", "deps"];

/// Extensions of files that are code, even when named like a licence (`license.rs`).
const CODE: &[&str] = &[
    "rs", "toml", "json", "c", "h", "cc", "cpp", "py", "sh", "js", "ts", "yml", "yaml", "html", "xml", "lock",
];

fn is_licence_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let stem_ok = ["licen", "copying", "notice", "copyright", "unlicense"].iter().any(|p| n.starts_with(p));
    let code = Path::new(&n).extension().and_then(|e| e.to_str()).is_some_and(|e| CODE.contains(&e));
    stem_ok && !code
}

fn listed(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

fn is_licence_file(p: &Path) -> bool {
    p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(is_licence_name)
}

/// Code bundled from elsewhere keeps its own notices: licence files up to three levels down.
fn walk_bundled(d: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    for p in listed(d) {
        if p.is_dir() && depth < 3 {
            walk_bundled(&p, depth + 1, out);
        } else if is_licence_file(&p) {
            out.push(p);
        }
    }
}

/// The licence files in a crate's directory, sorted, relative to it.
#[must_use]
pub fn files(dir: &Path, license_file: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = listed(dir).into_iter().filter(|p| is_licence_file(p)).collect();
    for b in BUNDLED_DIRS {
        let d = dir.join(b);
        if d.is_dir() {
            walk_bundled(&d, 1, &mut out);
        }
    }
    if let Some(f) = license_file
        && f.is_file()
        && !out.contains(&f.to_path_buf())
    {
        out.insert(0, f.to_path_buf());
    }
    out.into_iter().map(|p| p.strip_prefix(dir).map(Path::to_path_buf).unwrap_or(p)).collect()
}

/// Which licences a text is, by its wording (none for a NOTICE or a list of authors).
#[must_use]
pub fn recognise(text: &str) -> Vec<&'static str> {
    // Some crates write the licence as a code comment (`// Permission to use…`): the markers
    // at the start of each line go, then all whitespace counts as one space.
    let uncommented: String = text
        .lines()
        .map(|l| l.trim_start().trim_start_matches(['/', '*', '#', ';', '-', '!']).trim())
        .collect::<Vec<_>>()
        .join(" ");
    let t: String = uncommented.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    let has = |s: &str| t.contains(s);
    let mut out = Vec::new();
    if has("permission is hereby granted, free of charge, to any person obtaining a copy") {
        out.push("MIT");
    }
    if has("apache license")
        && has("version 2.0")
        && (has("terms and conditions for use, reproduction, and distribution")
            || has("licensed under the apache license"))
    {
        out.push("Apache-2.0");
    }
    if has("llvm exceptions to the apache 2.0 license") {
        out.push("LLVM-exception");
    }
    if has("redistribution and use in source and binary forms") {
        out.push(if has("neither the name") || has("may be used to endorse or promote") {
            "BSD-3-Clause"
        } else {
            "BSD-2-Clause"
        });
    }
    if has(
        "permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted",
    ) {
        out.push(
            if has("provided that the above copyright notice and this permission notice appear in all copies")
            {
                "ISC"
            } else {
                "0BSD"
            },
        );
    }
    if has("this software is provided 'as-is'") && has("altered source versions must be plainly marked") {
        out.push("Zlib");
    }
    if has("this is free and unencumbered software released into the public domain") {
        out.push("Unlicense");
    }
    if has("mozilla public license version 2.0")
        || has("mozilla public license, version 2.0")
        || has("mozilla public license, v. 2.0")
    {
        out.push("MPL-2.0");
    }
    if has("unicode license v3") {
        // It reuses MIT's grant sentence, so it isn't MIT as well.
        out.retain(|l| *l != "MIT");
        out.push("Unicode-3.0");
    }
    if has("boost software license - version 1.0") {
        out.push("BSL-1.0");
    }
    if has("cc0 1.0 universal") {
        out.push("CC0-1.0");
    }
    if has("community data license agreement - permissive - version 2.0") {
        out.push("CDLA-Permissive-2.0");
    }
    out
}

fn tidy(s: &str) -> String {
    let lines: Vec<&str> = s.lines().map(str::trim_end).collect();
    let end = lines.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1);
    let start = lines.iter().position(|l| !l.is_empty()).unwrap_or(end);
    lines[start..end].join("\n")
}

fn authors_line(p: &Package) -> String {
    let names: Vec<String> = p
        .authors
        .iter()
        .map(|a| a.split('<').next().unwrap_or(a).trim().to_string()) // no e-mail addresses
        .filter(|a| !a.is_empty())
        .collect();
    if names.is_empty() { format!("the {} developers", p.name) } else { names.join(", ") }
}

/// The standard text for `id`, with its copyright line naming the crate's authors.
fn standard(id: &str, p: &Package) -> Option<String> {
    let (_, body) = STANDARD.iter().find(|(s, _)| *s == id)?;
    let body = tidy(body);
    if !HAS_COPYRIGHT_LINE.contains(&id) {
        return Some(body);
    }
    let who = authors_line(p);
    Some(
        body.lines()
            .map(|l| {
                if l.trim_start().starts_with("Copyright") && l.contains('<') {
                    format!("Copyright (c) {who}")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// What a crate's licence texts came to.
#[derive(Debug, Default)]
pub struct Found {
    /// The texts, files first (in file order), then standard texts.
    pub texts: Vec<Text>,
    /// Plain-word notes for the person reading (a standard text used, and why).
    pub notes: Vec<String>,
    /// Problems that stop the build.
    pub problems: Vec<String>,
}

/// The licence texts for one crate, given its parsed licence.
#[must_use]
pub fn for_package(p: &Package, licence: &Expr) -> Found {
    let mut found = Found::default();
    let mut covered: Vec<&'static str> = Vec::new();
    for rel in files(&p.dir, p.license_file.as_deref()) {
        let path = p.dir.join(&rel);
        let Ok(bytes) = fs::read(&path) else {
            found.problems.push(format!("{} {}: can't read {}", p.name, p.version, rel.display()));
            continue;
        };
        let body = tidy(&String::from_utf8_lossy(&bytes).replace("\r\n", "\n"));
        if body.is_empty() {
            continue;
        }
        covered.extend(recognise(&body));
        found.texts.push(Text { body, file: Some(rel.to_string_lossy().replace('\\', "/")) });
    }
    for id in licence.ids() {
        if covered.iter().any(|c| c.eq_ignore_ascii_case(&id)) {
            continue;
        }
        match standard(&id, p) {
            Some(body) => {
                found.notes.push(format!("No {id} text in the package: the standard {id} text is shown."));
                found.texts.push(Text { body, file: None });
            }
            None => found.problems.push(format!(
                "{} {}: its licence names {id}, but the package has no {id} text and there's no standard text for it in licences/texts/",
                p.name, p.version
            )),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spdx::parse;

    fn package(dir: &Path, authors: &[&str]) -> Package {
        Package {
            name: "demo".into(),
            version: "1.2.3".into(),
            license: None,
            license_file: None,
            authors: authors.iter().map(ToString::to_string).collect(),
            repository: None,
            source: None,
            dir: dir.to_path_buf(),
        }
    }

    fn write(dir: &Path, rel: &str, body: &str) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn finds_the_licence_files_and_bundled_notices() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "LICENSE-MIT",
            "LICENSE-APACHE",
            "licence.md",
            "COPYING",
            "NOTICE",
            "src/lib.rs",
            "README.md",
            "license.rs",
            "third_party/fiat/LICENSE",
            "vendor/a/b/COPYRIGHT",
            "vendor/a/b/c/d/LICENSE",
        ] {
            write(d.path(), f, "x");
        }
        let names: Vec<String> =
            files(d.path(), None).iter().map(|p| p.to_string_lossy().into_owned()).collect();
        assert_eq!(
            names,
            [
                "COPYING",
                "LICENSE-APACHE",
                "LICENSE-MIT",
                "NOTICE",
                "licence.md",
                "third_party/fiat/LICENSE",
                "vendor/a/b/COPYRIGHT"
            ]
        );
        // license.rs is code; vendor/a/b/c/d is more than three levels down.
    }

    #[test]
    fn a_license_file_elsewhere_counts() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "legal/TERMS.txt", "x");
        assert_eq!(
            files(d.path(), Some(&d.path().join("legal/TERMS.txt"))),
            [PathBuf::from("legal/TERMS.txt")]
        );
    }

    #[test]
    fn recognises_licences_by_their_wording() {
        let std = |id: &str| STANDARD.iter().find(|(s, _)| *s == id).unwrap().1;
        for (id, _) in STANDARD {
            assert_eq!(recognise(std(id)), [*id], "{id}");
        }
        assert!(
            recognise("Copyright 2024 The Authors\nThis product includes software developed at…").is_empty(),
            "a NOTICE"
        );
        let commented: String = std("ISC").lines().map(|l| ["// ", l, "\n"].concat()).collect();
        assert_eq!(recognise(&commented), ["ISC"], "written as a code comment");
        let starred: String = std("MIT").lines().map(|l| [" * ", l, "\n"].concat()).collect();
        assert_eq!(recognise(&format!("/*\n{starred} */")), ["MIT"]);
    }

    #[test]
    fn dual_licensed_crate_with_both_files_needs_no_standard_text() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            "LICENSE-MIT",
            &STANDARD
                .iter()
                .find(|(s, _)| *s == "MIT")
                .unwrap()
                .1
                .replace("<year> <copyright holders>", "2020 Demo"),
        );
        write(d.path(), "LICENSE-APACHE", STANDARD.iter().find(|(s, _)| *s == "Apache-2.0").unwrap().1);
        let f = for_package(&package(d.path(), &[]), &parse("MIT OR Apache-2.0").unwrap());
        assert!(f.problems.is_empty() && f.notes.is_empty(), "{f:?}");
        assert_eq!(
            f.texts.iter().map(|t| t.file.as_deref().unwrap()).collect::<Vec<_>>(),
            ["LICENSE-APACHE", "LICENSE-MIT"]
        );
        assert!(
            f.texts[1].body.contains("Copyright (c) 2020 Demo"),
            "the crate's own copyright line is kept"
        );
    }

    #[test]
    fn a_crate_without_files_gets_standard_texts_naming_its_authors() {
        let d = tempfile::tempdir().unwrap();
        let f = for_package(
            &package(d.path(), &["Ann Example <ann@example.net>", "Bo"]),
            &parse("MIT/Apache-2.0").unwrap(),
        );
        assert_eq!(f.problems, Vec::<String>::new());
        assert_eq!(f.texts.len(), 2);
        assert!(f.texts[0].body.contains("Copyright (c) Ann Example, Bo"), "{}", f.texts[0].body);
        assert!(!f.texts[0].body.contains("ann@example.net"), "no e-mail addresses");
        assert_eq!(f.notes.len(), 2);
        assert!(f.texts.iter().all(|t| t.file.is_none()));
    }

    #[test]
    fn no_authors_means_the_crates_developers() {
        let d = tempfile::tempdir().unwrap();
        let f = for_package(&package(d.path(), &[]), &parse("ISC").unwrap());
        assert!(f.texts[0].body.contains("Copyright (c) the demo developers"), "{}", f.texts[0].body);
    }

    #[test]
    fn an_exception_is_shown_too() {
        let d = tempfile::tempdir().unwrap();
        let f = for_package(&package(d.path(), &[]), &parse("Apache-2.0 WITH LLVM-exception").unwrap());
        assert_eq!(f.texts.len(), 2);
        assert!(f.texts[1].body.contains("LLVM Exceptions"));
    }

    #[test]
    fn a_notice_is_always_kept() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "NOTICE", "Demo\nCopyright 2024 The Demo Authors\r\n\r\n");
        let f = for_package(&package(d.path(), &[]), &parse("Apache-2.0").unwrap());
        assert_eq!(f.texts[0].file.as_deref(), Some("NOTICE"));
        assert_eq!(
            f.texts[0].body, "Demo\nCopyright 2024 The Demo Authors",
            "CRLF and trailing blank lines tidied"
        );
        assert!(f.texts[1].file.is_none(), "and the standard Apache text, which the package lacks");
    }

    #[test]
    fn a_licence_with_no_text_anywhere_stops_the_build() {
        let d = tempfile::tempdir().unwrap();
        let f = for_package(&package(d.path(), &[]), &parse("Made-Up-1.0").unwrap());
        assert_eq!(f.problems.len(), 1);
    }
}
