//! SPDX licence expressions, as crates write them in Cargo.toml's `license`.
//!
//! The grammar is SPDX's (`AND` binds tighter than `OR`, `WITH` names an exception,
//! parentheses group), plus what crates.io still accepts from before it: `MIT/Apache-2.0`,
//! where `/` means `OR`. Operators are matched in any case (`and`, `Or`), as cargo does.

use std::fmt;

/// A parsed licence expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// One licence, maybe with an exception (`Apache-2.0 WITH LLVM-exception`).
    Licence {
        /// The SPDX id (`MIT`, `GPL-2.0+`).
        id: String,
        /// The SPDX exception id, after `WITH`.
        exception: Option<String>,
    },
    /// Both apply.
    And(Box<Expr>, Box<Expr>),
    /// Either may be chosen.
    Or(Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Id(String),
    And,
    Or,
    With,
    Open,
    Close,
}

fn tokens(s: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut Vec<Token>| {
        if word.is_empty() {
            return;
        }
        out.push(match word.to_ascii_uppercase().as_str() {
            "AND" => Token::And,
            "OR" => Token::Or,
            "WITH" => Token::With,
            _ => Token::Id(word.clone()),
        });
        word.clear();
    };
    for c in s.chars() {
        match c {
            '(' | ')' | '/' => {
                flush(&mut word, &mut out);
                out.push(match c {
                    '(' => Token::Open,
                    ')' => Token::Close,
                    _ => Token::Or, // the pre-SPDX `MIT/Apache-2.0`
                });
            }
            c if c.is_whitespace() => flush(&mut word, &mut out),
            c => word.push(c),
        }
    }
    flush(&mut word, &mut out);
    out
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut left = self.and()?;
        while self.peek() == Some(&Token::Or) {
            self.next();
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.atom()?;
        while self.peek() == Some(&Token::And) {
            self.next();
            left = Expr::And(Box::new(left), Box::new(self.atom()?));
        }
        Ok(left)
    }

    fn atom(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::Open) => {
                let inner = self.or()?;
                match self.next() {
                    Some(Token::Close) => Ok(inner),
                    _ => Err("a bracket isn't closed".into()),
                }
            }
            Some(Token::Id(id)) => {
                let exception = if self.peek() == Some(&Token::With) {
                    self.next();
                    match self.next() {
                        Some(Token::Id(e)) => Some(e),
                        _ => return Err(format!("nothing after WITH in {id} WITH")),
                    }
                } else {
                    None
                };
                Ok(Expr::Licence { id, exception })
            }
            Some(t) => Err(format!("{t:?} where a licence should be")),
            None => Err("it ends where a licence should be".into()),
        }
    }
}

/// Parses a licence expression.
///
/// # Errors
/// When it isn't one: empty, unbalanced brackets, an operator with nothing on one side.
pub fn parse(s: &str) -> Result<Expr, String> {
    let mut p = Parser { tokens: tokens(s), at: 0 };
    let e = p.or().map_err(|why| format!("\"{s}\": {why}"))?;
    if p.at < p.tokens.len() {
        return Err(format!("\"{s}\": something after the end ({:?})", p.tokens[p.at]));
    }
    Ok(e)
}

impl Expr {
    /// Every licence and exception id it names, in order, once each.
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<String>) {
        match self {
            Expr::Licence { id, exception } => {
                for x in std::iter::once(id).chain(exception) {
                    if !out.contains(x) {
                        out.push(x.clone());
                    }
                }
            }
            Expr::And(a, b) | Expr::Or(a, b) => {
                a.collect(out);
                b.collect(out);
            }
        }
    }

    /// Whether the expression can be met using only licences `ok` accepts. `ok` is given each
    /// licence as policies write it: `MIT`, or `Apache-2.0 WITH LLVM-exception`.
    pub fn satisfied_by(&self, ok: &dyn Fn(&str) -> bool) -> bool {
        match self {
            Expr::Licence { id, exception: None } => ok(id),
            Expr::Licence { id, exception: Some(e) } => ok(&format!("{id} WITH {e}")),
            Expr::And(a, b) => a.satisfied_by(ok) && b.satisfied_by(ok),
            Expr::Or(a, b) => a.satisfied_by(ok) || b.satisfied_by(ok),
        }
    }

    /// The same expression with the operands of each `AND` and `OR` in a fixed order, so
    /// `Apache-2.0 OR MIT` and `MIT OR Apache-2.0` compare equal.
    #[must_use]
    pub fn normalised(&self) -> Expr {
        fn flatten(e: &Expr, and: bool, out: &mut Vec<Expr>) {
            match e {
                Expr::And(a, b) if and => {
                    flatten(a, and, out);
                    flatten(b, and, out);
                }
                Expr::Or(a, b) if !and => {
                    flatten(a, and, out);
                    flatten(b, and, out);
                }
                other => out.push(other.normalised()),
            }
        }
        let rebuild = |and: bool| {
            let mut parts = Vec::new();
            flatten(self, and, &mut parts);
            parts.sort_by_key(ToString::to_string);
            parts.dedup();
            parts
                .into_iter()
                .reduce(|a, b| {
                    if and { Expr::And(Box::new(a), Box::new(b)) } else { Expr::Or(Box::new(a), Box::new(b)) }
                })
                .unwrap_or_else(|| self.clone())
        };
        match self {
            Expr::Licence { .. } => self.clone(),
            Expr::And(..) => rebuild(true),
            Expr::Or(..) => rebuild(false),
        }
    }

    fn precedence(&self) -> u8 {
        match self {
            Expr::Or(..) => 0,
            Expr::And(..) => 1,
            Expr::Licence { .. } => 2,
        }
    }

    fn write_side(&self, f: &mut fmt::Formatter<'_>, parent: u8) -> fmt::Result {
        if self.precedence() < parent { write!(f, "({self})") } else { write!(f, "{self}") }
    }
}

/// The canonical form: `MIT OR Apache-2.0`, brackets only where needed.
impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expr::Licence { id, exception: None } => f.write_str(id),
            Expr::Licence { id, exception: Some(e) } => write!(f, "{id} WITH {e}"),
            Expr::And(a, b) => {
                a.write_side(f, 1)?;
                f.write_str(" AND ")?;
                b.write_side(f, 1)
            }
            Expr::Or(a, b) => {
                a.write_side(f, 0)?;
                f.write_str(" OR ")?;
                b.write_side(f, 0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(s: &str) -> String {
        parse(s).unwrap().to_string()
    }

    #[test]
    fn reads_what_crates_write() {
        assert_eq!(canon("MIT"), "MIT");
        assert_eq!(canon("MIT OR Apache-2.0"), "MIT OR Apache-2.0");
        assert_eq!(canon("MIT/Apache-2.0"), "MIT OR Apache-2.0", "the pre-SPDX slash");
        assert_eq!(canon("mit or apache-2.0"), "mit OR apache-2.0", "operators in any case");
        assert_eq!(canon("(MIT OR Apache-2.0) AND ISC"), "(MIT OR Apache-2.0) AND ISC");
        assert_eq!(
            canon("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"),
            "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"
        );
        assert_eq!(canon("((MIT))"), "MIT");
        assert_eq!(canon("GPL-2.0+"), "GPL-2.0+");
    }

    #[test]
    fn and_binds_tighter_than_or() {
        let e = parse("MIT OR Apache-2.0 AND ISC").unwrap();
        assert!(matches!(e, Expr::Or(..)));
        assert_eq!(e.to_string(), "MIT OR Apache-2.0 AND ISC");
    }

    #[test]
    fn names_every_id_once() {
        assert_eq!(
            parse("(MIT OR Apache-2.0) AND (ISC OR MIT)").unwrap().ids(),
            ["MIT", "Apache-2.0", "ISC"]
        );
        assert_eq!(parse("Apache-2.0 WITH LLVM-exception").unwrap().ids(), ["Apache-2.0", "LLVM-exception"]);
    }

    #[test]
    fn order_doesnt_matter_once_normalised() {
        let n = |s: &str| parse(s).unwrap().normalised().to_string();
        assert_eq!(n("MIT OR Apache-2.0"), n("Apache-2.0 OR MIT"));
        assert_eq!(n("(MIT OR Apache-2.0) AND ISC"), n("ISC AND (Apache-2.0 OR MIT)"));
        assert_eq!(n("MIT OR Apache-2.0 OR MIT"), "Apache-2.0 OR MIT", "repeats dropped");
        assert_ne!(n("MIT AND ISC"), n("MIT OR ISC"));
    }

    #[test]
    fn checks_against_a_policy() {
        let ok = |l: &str| ["MIT", "ISC", "Apache-2.0 WITH LLVM-exception"].contains(&l);
        assert!(parse("MIT OR GPL-3.0").unwrap().satisfied_by(&ok), "one side of OR is enough");
        assert!(!parse("MIT AND GPL-3.0").unwrap().satisfied_by(&ok), "both sides of AND");
        assert!(parse("Apache-2.0 WITH LLVM-exception").unwrap().satisfied_by(&ok));
        assert!(!parse("Apache-2.0").unwrap().satisfied_by(&ok), "the exception is part of the licence");
        assert!(parse("(GPL-3.0 OR MIT) AND ISC").unwrap().satisfied_by(&ok));
    }

    #[test]
    fn refuses_what_isnt_an_expression() {
        for bad in ["", "MIT OR", "AND MIT", "(MIT", "MIT)", "MIT Apache-2.0", "MIT WITH", "MIT OR OR ISC"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
