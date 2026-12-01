//! Checking Halite ID's signed tokens: JWTs signed with ES256 (ECDSA P-256, SHA-256),
//! against the public keys Halite ID publishes (its JWKS). Only ES256 is accepted, so a
//! token can't pick a weaker algorithm (or `none`).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use serde_json::Value;

/// Base64url without padding, as JWTs use.
#[must_use]
pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes base64url without padding.
#[must_use]
pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).ok()
}

/// Longest token accepted, in bytes.
pub const MAX_TOKEN: usize = 16 * 1024;

/// One public key: its id and the uncompressed P-256 point (`04 || x || y`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// The key id (`kid`), if any.
    pub kid: Option<String>,
    /// The point.
    pub point: Vec<u8>,
}

/// Halite ID's signing keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Keys(pub Vec<Key>);

impl Keys {
    /// The P-256 signing keys of a JWKS document; others are skipped.
    #[must_use]
    pub fn from_jwks(jwks: &Value) -> Self {
        let keys = jwks.get("keys").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        Self(keys.iter().filter_map(p256).collect())
    }
}

fn p256(jwk: &Value) -> Option<Key> {
    let field = |name| jwk.get(name).and_then(Value::as_str);
    if field("kty")? != "EC" || field("crv")? != "P-256" {
        return None;
    }
    if field("use").is_some_and(|u| u != "sig") || field("alg").is_some_and(|a| a != "ES256") {
        return None;
    }
    let (x, y) = (b64url_decode(field("x")?)?, b64url_decode(field("y")?)?);
    if x.len() != 32 || y.len() != 32 {
        return None;
    }
    let mut point = Vec::with_capacity(65);
    point.push(4);
    point.extend_from_slice(&x);
    point.extend_from_slice(&y);
    Some(Key { kid: field("kid").map(str::to_owned), point })
}

/// Why a token was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoseError {
    /// Not a well-formed JWT.
    Malformed,
    /// Signed with something other than ES256.
    Algorithm,
    /// No published key matches its `kid`.
    UnknownKey,
    /// The signature doesn't check out.
    Signature,
}

impl std::fmt::Display for JoseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Malformed => "not a well-formed token",
            Self::Algorithm => "signed with an unexpected algorithm",
            Self::UnknownKey => "signed with an unknown key",
            Self::Signature => "the signature doesn't check out",
        })
    }
}

impl std::error::Error for JoseError {}

/// The claims of a JWT, read without checking the signature. Only for tokens the app
/// holds but doesn't need to trust itself (the access token, which the server checks).
#[must_use]
pub fn claims_unverified(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let (_, payload) = (parts.next()?, parts.next()?);
    serde_json::from_slice(&b64url_decode(payload)?).ok()
}

/// The claims of `token`, once its ES256 signature checks out against one of `keys`.
/// (The claims' meaning, such as expiry and audience, is the caller's to check.)
///
/// # Errors
/// See [`JoseError`].
pub fn verify(token: &str, keys: &Keys) -> Result<Value, JoseError> {
    if token.len() > MAX_TOKEN {
        return Err(JoseError::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(JoseError::Malformed);
    };
    let header: Value = serde_json::from_slice(&b64url_decode(header).ok_or(JoseError::Malformed)?)
        .map_err(|_| JoseError::Malformed)?;
    if header.get("alg").and_then(Value::as_str) != Some("ES256") {
        return Err(JoseError::Algorithm);
    }
    let kid = header.get("kid").and_then(Value::as_str);
    let key = match kid {
        Some(kid) => keys.0.iter().find(|k| k.kid.as_deref() == Some(kid)),
        None if keys.0.len() == 1 => keys.0.first(),
        None => None,
    }
    .ok_or(JoseError::UnknownKey)?;
    let signature = b64url_decode(signature).ok_or(JoseError::Malformed)?;
    let signed = &token[..token.len() - token.rsplit('.').next().map_or(0, str::len) - 1];
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &key.point)
        .verify(signed.as_bytes(), &signature)
        .map_err(|_| JoseError::Signature)?;
    let claims: Value = serde_json::from_slice(&b64url_decode(payload).ok_or(JoseError::Malformed)?)
        .map_err(|_| JoseError::Malformed)?;
    if claims.is_object() { Ok(claims) } else { Err(JoseError::Malformed) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Signer;
    use serde_json::json;

    #[test]
    fn a_signed_token_checks_out_and_a_changed_one_does_not() {
        let signer = Signer::new("k1");
        let keys = Keys::from_jwks(&signer.jwks());
        let token = signer.sign(&json!({"sub": "42"}));
        assert_eq!(verify(&token, &keys).unwrap()["sub"], "42");

        // Another payload under the same signature.
        let mut parts: Vec<&str> = token.split('.').collect();
        let other = b64url(br#"{"sub":"1"}"#);
        parts[1] = &other;
        assert_eq!(verify(&parts.join("."), &keys), Err(JoseError::Signature));
    }

    #[test]
    fn another_key_or_algorithm_is_refused() {
        let token = Signer::new("k1").sign(&json!({"sub": "42"}));
        let stranger = Keys::from_jwks(&Signer::new("k1").jwks());
        assert_eq!(verify(&token, &stranger), Err(JoseError::Signature), "same kid, other key");
        let other_kid = Keys::from_jwks(&Signer::new("k2").jwks());
        assert_eq!(verify(&token, &other_kid), Err(JoseError::UnknownKey));

        let none = format!("{}.{}.", b64url(br#"{"alg":"none"}"#), b64url(br#"{"sub":"42"}"#));
        assert_eq!(verify(&none, &stranger), Err(JoseError::Algorithm));
        let hs = format!("{}.{}.c2ln", b64url(br#"{"alg":"HS256","kid":"k1"}"#), b64url(br#"{"sub":"42"}"#));
        assert_eq!(verify(&hs, &stranger), Err(JoseError::Algorithm));
    }

    #[test]
    fn malformed_tokens_are_refused() {
        let keys = Keys::from_jwks(&Signer::new("k1").jwks());
        for bad in ["", "a", "a.b", "a.b.c.d", "!.!.!", &"a".repeat(MAX_TOKEN + 1)] {
            assert!(verify(bad, &keys).is_err(), "{bad:.20}");
        }
    }

    #[test]
    fn only_p256_signing_keys_are_taken() {
        let good = Signer::new("k1").jwks()["keys"][0].clone();
        let mut enc = good.clone();
        enc["use"] = json!("enc");
        let mut rsa = good.clone();
        rsa["kty"] = json!("RSA");
        let mut short = good.clone();
        short["x"] = json!(b64url(&[1; 31]));
        let keys = Keys::from_jwks(&json!({"keys": [enc, rsa, short, good]}));
        assert_eq!(keys.0.len(), 1);
        assert_eq!(keys.0[0].kid.as_deref(), Some("k1"));
    }
}
