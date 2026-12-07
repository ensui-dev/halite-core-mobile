//! `otpauth://` URIs, the format services put in their two-factor QR codes:
//! `otpauth://totp/Issuer:account?secret=BASE32&issuer=Issuer&algorithm=SHA1&digits=6&period=30`.
//!
//! Supported: TOTP with SHA-1, SHA-256 or SHA-512, 6 or 8 digits, every 30 or 60 seconds
//! (what nearly every service issues, and what the Enter-a-setup-key form offers). Anything
//! else is refused, saying what it is in plain words.

use std::fmt;

use halite_auth::totp;
use zeroize::Zeroizing;

use crate::vault;

/// Shortest secret accepted, in bytes (80 bits; some services still issue these).
pub const MIN_SECRET_BYTES: usize = 10;

/// The hash a code is made with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Algorithm {
    /// SHA-1, what nearly every service uses.
    #[default]
    Sha1,
    /// SHA-256.
    Sha256,
    /// SHA-512.
    Sha512,
}

/// How an account's codes are made: the hash, how many digits, how often they change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CodeSettings {
    /// The hash.
    pub algorithm: Algorithm,
    /// Digits per code: 6 or 8.
    pub digits: u8,
    /// Seconds per code: 30 or 60.
    pub period: u8,
}

impl Default for CodeSettings {
    fn default() -> Self {
        Self { algorithm: Algorithm::Sha1, digits: 6, period: 30 }
    }
}

impl CodeSettings {
    /// Whether these are settings Halite makes codes for.
    #[must_use]
    pub fn is_supported(self) -> bool {
        matches!(self.digits, 6 | 8) && matches!(self.period, 30 | 60)
    }
}

/// An account read from an `otpauth://` URI.
#[derive(Clone, PartialEq, Eq)]
pub struct OtpAuth {
    /// Who issued it (the service), possibly empty.
    pub issuer: String,
    /// The account name at that service (an email address, a login…).
    pub account: String,
    /// The shared secret (wiped from memory when dropped).
    pub secret: Zeroizing<Vec<u8>>,
    /// How its codes are made.
    pub settings: CodeSettings,
}

impl fmt::Debug for OtpAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtpAuth")
            .field("issuer", &self.issuer)
            .field("account", &self.account)
            .field("secret", &"<redacted>")
            .field("settings", &self.settings)
            .finish()
    }
}

/// Why a URI was refused, in words a screen can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// Not an `otpauth://` URI at all.
    NotOtpAuth,
    /// HOTP (counter-based) codes.
    Hotp,
    /// A parameter value Halite doesn't support (name, value).
    Unsupported(&'static str, String),
    /// The secret is missing, isn't base32, or is too short.
    BadSecret,
    /// Broken percent-encoding or an empty label.
    Malformed,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOtpAuth => f.write_str("That isn't a setup link. It starts with otpauth://."),
            Self::Hotp => f.write_str(
                "Counter-based (HOTP) codes aren't supported; ask the service for a time-based (TOTP) code.",
            ),
            // Plain sentences (D11 rule 4: no raw parameters); the value only when it's tidy.
            Self::Unsupported(name, value) => {
                let number = (1..=3).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit());
                let upper = value.to_ascii_uppercase();
                let algorithm = match upper.as_str() {
                    "MD5" => Some("MD5"),
                    "SHA224" | "SHA-224" => Some("SHA-224"),
                    "SHA384" | "SHA-384" => Some("SHA-384"),
                    _ => None,
                };
                match (*name, number, algorithm) {
                    ("Digits", true, _) => {
                        write!(f, "This account uses {value}-digit codes, which Halite Vault can't make.")
                    }
                    ("Period", true, _) => write!(
                        f,
                        "This account uses codes that change every {value} seconds, which Halite Vault can't make."
                    ),
                    ("Algorithm", _, Some(algorithm)) => {
                        write!(
                            f,
                            "This account uses the {algorithm} algorithm, which Halite Vault can't make codes with."
                        )
                    }
                    _ => f.write_str("This account uses code settings Halite Vault can't make."),
                }
            }
            Self::BadSecret => f.write_str("The secret key is missing or invalid."),
            Self::Malformed => f.write_str("The setup code is malformed."),
        }
    }
}

impl std::error::Error for ParseError {}

fn percent_decode(s: &str) -> Result<String, ParseError> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3).ok_or(ParseError::Malformed)?;
                let hex = std::str::from_utf8(hex).map_err(|_| ParseError::Malformed)?;
                out.push(u8::from_str_radix(hex, 16).map_err(|_| ParseError::Malformed)?);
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
    String::from_utf8(out).map_err(|_| ParseError::Malformed)
}

/// Reads an `otpauth://` URI.
///
/// # Errors
/// [`ParseError`] saying what's wrong or unsupported.
pub fn parse(uri: &str) -> Result<OtpAuth, ParseError> {
    let uri = uri.trim();
    let rest = uri
        .get(..10)
        .filter(|s| s.eq_ignore_ascii_case("otpauth://"))
        .map(|_| &uri[10..])
        .ok_or(ParseError::NotOtpAuth)?;
    let (kind, rest) = rest.split_once('/').ok_or(ParseError::Malformed)?;
    if kind.eq_ignore_ascii_case("hotp") {
        return Err(ParseError::Hotp);
    }
    if !kind.eq_ignore_ascii_case("totp") {
        return Err(ParseError::NotOtpAuth);
    }
    let (label, query) = rest.split_once('?').unwrap_or((rest, ""));
    let label = percent_decode(label)?;
    let (label_issuer, account) = match label.split_once(':') {
        Some((i, a)) => (i.trim().to_owned(), a.trim().to_owned()),
        None => (String::new(), label.trim().to_owned()),
    };
    let (mut secret, mut issuer, mut settings) = (None, None, CodeSettings::default());
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode(value)?;
        match key.to_ascii_lowercase().as_str() {
            "secret" => secret = Some(value),
            "issuer" => issuer = Some(value.trim().to_owned()),
            "algorithm" => {
                settings.algorithm = match value.to_ascii_uppercase().as_str() {
                    "SHA1" => Algorithm::Sha1,
                    "SHA256" => Algorithm::Sha256,
                    "SHA512" => Algorithm::Sha512,
                    _ => return Err(ParseError::Unsupported("Algorithm", value)),
                };
            }
            "digits" => match value.as_str() {
                "6" => settings.digits = 6,
                "8" => settings.digits = 8,
                _ => return Err(ParseError::Unsupported("Digits", value)),
            },
            "period" => match value.as_str() {
                "30" => settings.period = 30,
                "60" => settings.period = 60,
                _ => return Err(ParseError::Unsupported("Period", value)),
            },
            _ => {}
        }
    }
    let secret = secret
        .and_then(|s| totp::base32_decode(&s))
        .filter(|s| (MIN_SECRET_BYTES..=vault::MAX_SECRET).contains(&s.len()))
        .ok_or(ParseError::BadSecret)?;
    if account.is_empty() {
        return Err(ParseError::Malformed);
    }
    // The issuer parameter wins over the label prefix (Key URI Format).
    let issuer = issuer.filter(|i| !i.is_empty()).unwrap_or(label_issuer);
    // Refused here, not when saving: a vault or backup can't hold longer names (spec §4.4).
    if issuer.len() > vault::MAX_TEXT || account.len() > vault::MAX_TEXT {
        return Err(ParseError::Malformed);
    }
    Ok(OtpAuth { issuer, account, secret: Zeroizing::new(secret), settings })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

    #[test]
    fn reads_the_common_forms() {
        let a = parse(&format!("otpauth://totp/ACME%20Co:jane%40example.net?secret={SECRET}&issuer=ACME%20Co&algorithm=SHA1&digits=6&period=30")).unwrap();
        assert_eq!(
            (a.issuer.as_str(), a.account.as_str(), a.secret.len()),
            ("ACME Co", "jane@example.net", 20)
        );
        let b = parse(&format!("OTPAUTH://TOTP/jane?secret={}", SECRET.to_lowercase())).unwrap();
        assert_eq!((b.issuer.as_str(), b.account.as_str()), ("", "jane"));
        let c = parse(&format!("otpauth://totp/Old:jane?secret={SECRET}&issuer=New")).unwrap();
        assert_eq!(c.issuer, "New", "the issuer parameter wins");
        let made = totp::otpauth_uri("Halite ID", "mario-f", &c.secret);
        let d = parse(&made).unwrap();
        assert_eq!(
            (d.issuer.as_str(), d.account.as_str(), d.secret.clone()),
            ("Halite ID", "mario-f", c.secret.clone()),
            "halite-auth's own URIs round-trip"
        );
        assert!(!format!("{d:?}").contains(SECRET) && format!("{d:?}").contains("redacted"));
    }

    #[test]
    fn reads_the_code_settings() {
        let s = |q: &str| parse(&format!("otpauth://totp/x?secret={SECRET}{q}")).unwrap().settings;
        assert_eq!(s(""), CodeSettings::default());
        assert_eq!(s("&algorithm=SHA1&digits=6&period=30"), CodeSettings::default());
        assert_eq!(
            s("&algorithm=sha256&digits=8&period=60"),
            CodeSettings { algorithm: Algorithm::Sha256, digits: 8, period: 60 }
        );
        assert_eq!(s("&algorithm=SHA512").algorithm, Algorithm::Sha512);
    }

    #[test]
    fn refuses_what_it_cannot_use() {
        assert_eq!(parse("https://example.net"), Err(ParseError::NotOtpAuth));
        assert_eq!(parse(&format!("otpauth://hotp/x?secret={SECRET}&counter=1")), Err(ParseError::Hotp));
        assert_eq!(
            parse(&format!("otpauth://totp/x?secret={SECRET}&algorithm=MD5")),
            Err(ParseError::Unsupported("Algorithm", "MD5".into()))
        );
        assert_eq!(
            parse(&format!("otpauth://totp/x?secret={SECRET}&digits=7")),
            Err(ParseError::Unsupported("Digits", "7".into()))
        );
        assert_eq!(
            parse(&format!("otpauth://totp/x?secret={SECRET}&period=15")),
            Err(ParseError::Unsupported("Period", "15".into()))
        );
        assert_eq!(parse("otpauth://totp/x?secret=NOT*BASE32"), Err(ParseError::BadSecret));
        assert_eq!(parse("otpauth://totp/x?secret=JBSWY3DP"), Err(ParseError::BadSecret), "too short");
        assert_eq!(parse("otpauth://totp/x"), Err(ParseError::BadSecret));
        assert_eq!(parse(&format!("otpauth://totp/%E2%28?secret={SECRET}")), Err(ParseError::Malformed));
        assert_eq!(parse(&format!("otpauth://totp/%4?secret={SECRET}")), Err(ParseError::Malformed));
        assert_eq!(parse(&format!("otpauth://totp/Issuer:?secret={SECRET}")), Err(ParseError::Malformed));
        assert_eq!(parse("otpauth://totp/é?secret=ÿ"), Err(ParseError::BadSecret), "non-ASCII doesn't panic");
        assert_eq!(parse("otpauth:/"), Err(ParseError::NotOtpAuth));
    }

    #[test]
    fn unsupported_settings_are_said_in_plain_words() {
        let say = |q: &str| parse(&format!("otpauth://totp/x?secret={SECRET}&{q}")).unwrap_err().to_string();
        assert_eq!(say("digits=7"), "This account uses 7-digit codes, which Halite Vault can't make.");
        assert_eq!(
            say("period=15"),
            "This account uses codes that change every 15 seconds, which Halite Vault can't make."
        );
        assert_eq!(
            say("algorithm=sha384"),
            "This account uses the SHA-384 algorithm, which Halite Vault can't make codes with."
        );
        assert_eq!(
            say("algorithm=MD5"),
            "This account uses the MD5 algorithm, which Halite Vault can't make codes with."
        );
        assert_eq!(say("digits=%3Cscript%3E"), "This account uses code settings Halite Vault can't make.");
    }
}
