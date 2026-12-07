//! An account's website (DM26): where its codes are used, so the system's AutoFill can
//! suggest them there. Stored as a bare domain (`github.com`). Codes are suggested only on
//! that domain or its subdomains, never by guessing from the service's name, so a look-alike
//! domain gets nothing.

use std::fmt;

/// Longest domain, in bytes (DNS's limit).
pub const MAX_WEBSITE: usize = 253;

/// The input isn't a website.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidWebsite;

impl fmt::Display for InvalidWebsite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Enter a website like github.com.")
    }
}

impl std::error::Error for InvalidWebsite {}

/// The domain to store for what the person typed or pasted: lower case, without a scheme,
/// path, port, sign-in part or a leading `www.`, so `https://www.GitHub.com/login` is
/// `github.com`. Empty input is an empty website (none).
///
/// Only plain ASCII domains for now: a name in another script needs its `xn--` form.
///
/// # Errors
/// [`InvalidWebsite`] when it isn't a domain with at least two parts (`localhost`, an IP
/// address, spaces, other characters).
pub fn normalise(input: &str) -> Result<String, InvalidWebsite> {
    let mut s = input.trim();
    if s.is_empty() {
        return Ok(String::new());
    }
    if let Some(i) = s.find("://") {
        s = &s[i + 3..];
    }
    s = s.split(['/', '?', '#']).next().unwrap_or_default();
    s = s.rsplit('@').next().unwrap_or_default();
    s = s.split(':').next().unwrap_or_default();
    let lower = s.trim_end_matches('.').to_ascii_lowercase();
    let domain = lower.strip_prefix("www.").unwrap_or(&lower);
    if is_domain(domain) { Ok(domain.to_owned()) } else { Err(InvalidWebsite) }
}

/// Whether `domain` is already in stored form (what a vault file must hold).
#[must_use]
pub fn is_stored_form(domain: &str) -> bool {
    domain.is_empty() || normalise(domain).is_ok_and(|d| d == domain)
}

fn is_domain(d: &str) -> bool {
    let labels: Vec<&str> = d.split('.').collect();
    d.len() <= MAX_WEBSITE
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        })
        && !labels.last().is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether an account with `website` is for a page on `host`: the same domain or one of its
/// subdomains (`github.com` covers `gist.github.com`, not `github.com.evil.example` or
/// `notgithub.com`). An empty website matches nothing.
#[must_use]
pub fn matches(website: &str, host: &str) -> bool {
    if website.is_empty() {
        return false;
    }
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    host == website || host.strip_suffix(website).is_some_and(|rest| rest.ends_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_addresses_keep_only_the_domain() {
        for (input, want) in [
            ("github.com", "github.com"),
            ("  GitHub.com ", "github.com"),
            ("https://www.github.com/login?return=/x#top", "github.com"),
            ("http://user:pw@accounts.example.co.uk:8443/path", "accounts.example.co.uk"),
            ("example.com.", "example.com"),
            ("www.example.org", "example.org"),
            ("xn--bcher-kva.example", "xn--bcher-kva.example"),
            ("", ""),
            ("   ", ""),
        ] {
            assert_eq!(normalise(input).as_deref(), Ok(want), "{input:?}");
        }
    }

    #[test]
    fn things_that_arent_websites_are_refused() {
        for input in [
            "localhost",
            "github",
            "192.168.1.1",
            "git hub.com",
            "-github.com",
            "github-.com",
            "github..com",
            "bücher.example",
            "[::1]",
            "https://",
            &format!("{}.com", "a".repeat(64)),
            &format!("{}com", "abcdefghi.".repeat(26)),
        ] {
            assert_eq!(normalise(input), Err(InvalidWebsite), "{input:?}");
        }
        assert_eq!(InvalidWebsite.to_string(), "Enter a website like github.com.");
    }

    #[test]
    fn codes_are_suggested_on_the_domain_and_its_subdomains_only() {
        assert!(matches("github.com", "github.com"));
        assert!(matches("github.com", "gist.GitHub.com."));
        assert!(!matches("github.com", "notgithub.com"));
        assert!(!matches("github.com", "github.com.evil.example"));
        assert!(!matches("github.com", "com"));
        assert!(!matches("", "github.com"));
    }

    #[test]
    fn stored_form() {
        assert!(is_stored_form("") && is_stored_form("github.com"));
        assert!(!is_stored_form("GitHub.com") && !is_stored_form("www.github.com") && !is_stored_form("x"));
    }
}
