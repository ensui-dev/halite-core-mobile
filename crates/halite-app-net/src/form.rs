//! URL encoding for query strings and `application/x-www-form-urlencoded` bodies.

use std::fmt::Write as _;

/// `s` percent-encoded: letters, digits and `-._~` stay, every other byte becomes `%XX`.
#[must_use]
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `name=value` pairs, encoded and joined with `&`.
#[must_use]
pub fn encode_pairs(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&")
}

/// The pairs of a query string (without the `?`), decoded; `+` is a space. `None` when
/// an escape is broken or a value isn't UTF-8.
#[must_use]
pub fn parse_pairs(query: &str) -> Option<Vec<(String, String)>> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Some((decode(k)?, decode(v)?))
        })
        .collect()
}

fn decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = "a b&c=d/é~";
        let q = encode_pairs(&[("k y", text), ("x", "")]);
        assert_eq!(q, "k%20y=a%20b%26c%3Dd%2F%C3%A9~&x=");
        assert_eq!(parse_pairs(&q).unwrap(), vec![("k y".into(), text.into()), ("x".into(), String::new())]);
    }

    #[test]
    fn plus_is_a_space_and_broken_escapes_are_refused() {
        assert_eq!(parse_pairs("a=b+c").unwrap(), vec![("a".into(), "b c".into())]);
        assert!(parse_pairs("a=%4").is_none());
        assert!(parse_pairs("a=%zz").is_none());
        assert!(parse_pairs("a=%ff").is_none(), "not UTF-8");
        assert!(parse_pairs("a=%e2%82").is_none(), "cut-off UTF-8");
    }
}
