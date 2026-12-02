//! Signing in through Halite ID: OpenID Connect's authorization code flow for an app that
//! can't keep a secret (RFC 8252), with PKCE (S256), `state` and `nonce`, and a resource
//! indicator (RFC 8707) so the access token is for Halite CI/CD.
//!
//! 1. [`Provider::discover`] reads Halite ID's discovery document and signing keys.
//! 2. [`begin`] makes the sign-in URL to open in the browser, and the [`Pending`] secrets
//!    that stay in the app (the PKCE verifier never leaves it until the code exchange).
//! 3. The browser comes back on the redirect URI (a verified App Link); [`finish`] checks
//!    it, exchanges the code and checks the ID token.
//! 4. [`refresh`] renews the access token (Halite ID rotates the refresh token each time);
//!    [`revoke`] signs out.

use std::fmt;

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::form;
use crate::http::{NetError, Request, Response, Transport};
use crate::jose::{self, Keys};

/// How long a sign-in may stay open in the browser, in seconds.
pub const PENDING_LIFETIME: u64 = 10 * 60;
/// Clock difference tolerated between the phone and Halite ID, in seconds.
pub const SKEW: u64 = 5 * 60;
/// Renew the access token when it has less than this left, in seconds.
pub const REFRESH_MARGIN: u64 = 60;

/// Where to sign in, and what for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Halite ID's issuer URL.
    pub issuer: String,
    /// This app's client id at Halite ID.
    pub client_id: String,
    /// Where Halite ID sends the browser back (the App Link).
    pub redirect_uri: String,
    /// The app the access token is for (Halite CI/CD's URL).
    pub resource: String,
}

/// The owner's Halite ID.
pub const SUITE_ISSUER: &str = "https://halite-id.ensui.dev";

impl Config {
    /// A phone app of the owner's suite. Each app has its own client and its own App Link,
    /// `<issuer>/app/<path>/callback` (Halite ID's `[[android_app]]` path), so a link opens
    /// only that app; there is no shared default.
    #[must_use]
    pub fn for_app(client_id: &str, path: &str, resource: &str) -> Self {
        Self {
            issuer: SUITE_ISSUER.into(),
            client_id: client_id.into(),
            redirect_uri: format!("{SUITE_ISSUER}/app/{path}/callback"),
            resource: resource.into(),
        }
    }

    /// Halite CI/CD for Android.
    #[must_use]
    pub fn cicd_android() -> Self {
        Self::for_app("halite-cicd-android", "cicd", "https://halite-cicd.ensui.dev")
    }
}

/// Why signing in (or renewing) failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OidcError {
    /// No answer from the server.
    Net(NetError),
    /// Halite ID answered something unexpected (or refused the request).
    Server(String),
    /// The person declined, or Halite ID refused the sign-in (its message).
    Denied(String),
    /// The browser came back with something that isn't this sign-in's answer.
    BadCallback,
    /// The sign-in was left open too long; start again.
    Expired,
    /// The ID token doesn't check out.
    BadIdToken(String),
    /// The sign-in is over (refresh token expired, revoked or reused): sign in again. Device
    /// keys stay registered, so the phone keeps its key after signing in again.
    SignedOut(SignOutReason),
}

/// Why Halite ID ended a sign-in, from the `reason` it adds to a refused refresh. Each has
/// its sentence in the design's security states (pattern 17); [`Self::Unknown`] (no reason,
/// or one this version doesn't know) gets the generic one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignOutReason {
    /// The Halite ID password changed.
    PasswordChanged,
    /// A new authenticator was paired.
    AuthenticatorChanged,
    /// The person signed out everywhere from another device.
    SignedOutElsewhere,
    /// An admin reset the account.
    AccountReset,
    /// An admin disabled the account (the account-disabled state, not a plain sign-out).
    AccountDisabled,
    /// The sign-in reached its time limit.
    SessionExpired,
    /// The sign-in was revoked for this app.
    RevokedByApp,
    /// No reason given, or one this version doesn't know.
    Unknown,
}

impl SignOutReason {
    /// Reads Halite ID's `reason` field.
    #[must_use]
    pub fn parse(reason: Option<&str>) -> Self {
        match reason {
            Some("password_changed") => Self::PasswordChanged,
            Some("authenticator_changed") => Self::AuthenticatorChanged,
            Some("signed_out_elsewhere") => Self::SignedOutElsewhere,
            Some("account_reset") => Self::AccountReset,
            Some("account_disabled") => Self::AccountDisabled,
            Some("session_expired") => Self::SessionExpired,
            Some("revoked_by_app") => Self::RevokedByApp,
            _ => Self::Unknown,
        }
    }
}

impl fmt::Display for OidcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Net(e) => write!(f, "{e}"),
            Self::Server(e) => write!(f, "Halite ID answered unexpectedly: {e}"),
            Self::Denied(e) => write!(f, "Signing in was refused: {e}"),
            Self::BadCallback => {
                f.write_str("The browser came back with an answer that isn't from this sign-in.")
            }
            Self::Expired => f.write_str("The sign-in took too long. Start again."),
            Self::BadIdToken(e) => write!(f, "Halite ID's answer doesn't check out ({e})."),
            Self::SignedOut(_) => f.write_str("You've been signed out. Sign in again."),
        }
    }
}

impl std::error::Error for OidcError {}

impl From<NetError> for OidcError {
    fn from(e: NetError) -> Self {
        Self::Net(e)
    }
}

/// Halite ID's endpoints and signing keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// The issuer.
    pub issuer: String,
    /// Where the browser signs in.
    pub authorization_endpoint: String,
    /// Where codes and refresh tokens are exchanged.
    pub token_endpoint: String,
    /// Where tokens are revoked (RFC 7009), if Halite ID has it.
    pub revocation_endpoint: Option<String>,
    /// The signing keys.
    pub keys: Keys,
}

fn json(response: &Response) -> Result<Value, OidcError> {
    serde_json::from_slice(&response.body)
        .map_err(|_| OidcError::Server(format!("status {}, not JSON", response.status)))
}

fn https(v: Option<&Value>, what: &str) -> Result<String, OidcError> {
    match v.and_then(Value::as_str) {
        Some(s) if s.starts_with("https://") => Ok(s.to_owned()),
        _ => Err(OidcError::Server(format!("no https {what}"))),
    }
}

impl Provider {
    /// Reads the discovery document and the keys.
    ///
    /// # Errors
    /// [`OidcError::Net`], or [`OidcError::Server`] when the document is wrong (another
    /// issuer, a non-https endpoint, no keys).
    pub fn discover(transport: &dyn Transport, config: &Config) -> Result<Self, OidcError> {
        let url = format!("{}/.well-known/openid-configuration", config.issuer.trim_end_matches('/'));
        let response = transport.send(&Request::get(url))?;
        if !response.ok() {
            return Err(OidcError::Server(format!("discovery: status {}", response.status)));
        }
        let doc = json(&response)?;
        if doc.get("issuer").and_then(Value::as_str) != Some(config.issuer.as_str()) {
            return Err(OidcError::Server("the discovery document names another issuer".into()));
        }
        let jwks_uri = https(doc.get("jwks_uri"), "jwks_uri")?;
        let response = transport.send(&Request::get(jwks_uri))?;
        if !response.ok() {
            return Err(OidcError::Server(format!("keys: status {}", response.status)));
        }
        let keys = Keys::from_jwks(&json(&response)?);
        if keys.0.is_empty() {
            return Err(OidcError::Server("no usable signing keys".into()));
        }
        Ok(Self {
            issuer: config.issuer.clone(),
            authorization_endpoint: https(doc.get("authorization_endpoint"), "authorization endpoint")?,
            token_endpoint: https(doc.get("token_endpoint"), "token endpoint")?,
            revocation_endpoint: doc
                .get("revocation_endpoint")
                .map(|v| https(Some(v), "revocation endpoint"))
                .transpose()?,
            keys,
        })
    }
}

/// A sign-in waiting for the browser: secrets that stay in the app.
pub struct Pending {
    state: String,
    nonce: String,
    verifier: Zeroizing<String>,
    started: u64,
}

impl Pending {
    /// The sign-in's `state`: the platform lets through only the browser's answer that
    /// carries it (it isn't secret; it's in the sign-in URL).
    #[must_use]
    pub fn state(&self) -> &str {
        &self.state
    }
}

impl fmt::Debug for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pending(<redacted>)")
    }
}

fn random_token() -> Result<String, OidcError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(&mut *bytes).map_err(|_| OidcError::Server("no randomness".into()))?;
    Ok(jose::b64url(&*bytes))
}

/// The URL to open in the browser, and the secrets to keep until it comes back.
///
/// # Errors
/// Only when the system's random source fails.
pub fn begin(provider: &Provider, config: &Config, now: u64) -> Result<(String, Pending), OidcError> {
    let pending = Pending {
        state: random_token()?,
        nonce: random_token()?,
        verifier: Zeroizing::new(random_token()?),
        started: now,
    };
    let challenge = jose::b64url(digest(&SHA256, pending.verifier.as_bytes()).as_ref());
    let query = form::encode_pairs(&[
        ("response_type", "code"),
        ("client_id", &config.client_id),
        ("redirect_uri", &config.redirect_uri),
        ("scope", "openid profile"),
        ("state", &pending.state),
        ("nonce", &pending.nonce),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("resource", &config.resource),
    ]);
    let separator = if provider.authorization_endpoint.contains('?') { '&' } else { '?' };
    Ok((format!("{}{separator}{query}", provider.authorization_endpoint), pending))
}

/// Who signed in, and the tokens. Secrets are wiped from memory when dropped, and never
/// shown by `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The person's stable id at Halite ID (`sub`).
    pub subject: String,
    /// What to call them (their login or name).
    pub name: String,
    /// The access token for the resource.
    pub access_token: Zeroizing<String>,
    /// When it expires (unix seconds, the phone's clock).
    pub access_expires_at: u64,
    /// The refresh token.
    pub refresh_token: Zeroizing<String>,
    /// This phone's device key, as registered with Halite CI/CD (its id), if it is.
    #[serde(default)]
    pub device_key_id: Option<String>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Session({}, <tokens redacted>)", self.name)
    }
}

impl Session {
    /// Whether the access token needs renewing before use.
    #[must_use]
    pub fn needs_refresh(&self, now: u64) -> bool {
        now + REFRESH_MARGIN >= self.access_expires_at
    }

    /// The access token's id (`jti`), which device-key signatures include.
    #[must_use]
    pub fn access_jti(&self) -> Option<String> {
        jose::claims_unverified(&self.access_token)?.get("jti")?.as_str().map(str::to_owned)
    }

    /// The session as bytes, to keep encrypted.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(serde_json::to_vec(self).unwrap_or_default())
    }

    /// A session from [`Session::to_bytes`].
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}

/// Finishes a sign-in from the URL the browser came back on.
///
/// # Errors
/// [`OidcError::BadCallback`] (not this sign-in's answer), [`OidcError::Expired`],
/// [`OidcError::Denied`], or the code exchange's errors.
pub fn finish(
    transport: &dyn Transport,
    provider: &Provider,
    config: &Config,
    pending: &Pending,
    callback: &str,
    now: u64,
) -> Result<Session, OidcError> {
    let query = callback
        .strip_prefix(config.redirect_uri.as_str())
        .and_then(|rest| rest.strip_prefix('?'))
        .ok_or(OidcError::BadCallback)?;
    let query = query.split('#').next().unwrap_or_default();
    let pairs = Zeroizing::new(form::parse_pairs(query).ok_or(OidcError::BadCallback)?);
    let field = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    // The state comes first: an answer to some other request is never acted on.
    if field("state") != Some(pending.state.as_str()) {
        return Err(OidcError::BadCallback);
    }
    if now > pending.started + PENDING_LIFETIME {
        return Err(OidcError::Expired);
    }
    if let Some(error) = field("error") {
        return Err(OidcError::Denied(field("error_description").unwrap_or(error).to_owned()));
    }
    if field("iss").is_some_and(|iss| iss != provider.issuer) {
        return Err(OidcError::BadCallback);
    }
    let code = field("code").filter(|c| !c.is_empty()).ok_or(OidcError::BadCallback)?;
    let response = transport.send(&Request::post_form(
        &provider.token_endpoint,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &config.redirect_uri),
            ("client_id", &config.client_id),
            ("code_verifier", &pending.verifier),
            ("resource", &config.resource),
        ],
    ))?;
    session_from(&response, provider, config, Some(&pending.nonce), None, now)
}

/// Renews the access token. The refresh token is replaced too (Halite ID rotates it), so
/// the returned session must be kept and the old one dropped.
///
/// # Errors
/// [`OidcError::SignedOut`] when the sign-in is over; [`OidcError::Net`] when offline (the
/// session stays usable once back online).
pub fn refresh(
    transport: &dyn Transport,
    provider: &Provider,
    config: &Config,
    session: &Session,
    now: u64,
) -> Result<Session, OidcError> {
    let response = transport.send(&Request::post_form(
        &provider.token_endpoint,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &session.refresh_token),
            ("client_id", &config.client_id),
            ("resource", &config.resource),
        ],
    ))?;
    session_from(&response, provider, config, None, Some(session), now)
}

/// Signs out at Halite ID: revokes the refresh token, which ends the whole sign-in. Best
/// effort: the app forgets the tokens whatever this returns.
///
/// # Errors
/// When Halite ID can't be reached or refuses.
pub fn revoke(
    transport: &dyn Transport,
    provider: &Provider,
    config: &Config,
    session: &Session,
) -> Result<(), OidcError> {
    let Some(endpoint) = &provider.revocation_endpoint else { return Ok(()) };
    let response = transport.send(&Request::post_form(
        endpoint,
        &[
            ("token", &session.refresh_token),
            ("token_type_hint", "refresh_token"),
            ("client_id", &config.client_id),
        ],
    ))?;
    if response.ok() {
        Ok(())
    } else {
        Err(OidcError::Server(format!("revocation: status {}", response.status)))
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Zeroizing<String>,
    token_type: String,
    expires_in: u64,
    refresh_token: Option<Zeroizing<String>>,
    id_token: Option<String>,
}

fn session_from(
    response: &Response,
    provider: &Provider,
    config: &Config,
    nonce: Option<&str>,
    previous: Option<&Session>,
    now: u64,
) -> Result<Session, OidcError> {
    if !response.ok() {
        let body = json(response).ok();
        let field = |k: &str| body.as_ref().and_then(|v| v.get(k)?.as_str());
        return Err(match field("error") {
            Some("invalid_grant") if previous.is_some() => {
                OidcError::SignedOut(SignOutReason::parse(field("reason")))
            }
            Some(e) => OidcError::Denied(e.to_owned()),
            None => OidcError::Server(format!("token: status {}", response.status)),
        });
    }
    let tokens: TokenResponse = serde_json::from_slice(&response.body)
        .map_err(|_| OidcError::Server("the token answer is incomplete".into()))?;
    if !tokens.token_type.eq_ignore_ascii_case("bearer") {
        return Err(OidcError::Server(format!("unexpected token type {}", tokens.token_type)));
    }
    let identity = match (&tokens.id_token, previous) {
        (Some(id), _) => Some(check_id_token(id, provider, config, nonce, now)?),
        (None, Some(_)) => None,
        (None, None) => return Err(OidcError::BadIdToken("there is none".into())),
    };
    let (subject, name) = match (identity, previous) {
        (Some((sub, _)), Some(p)) if sub != p.subject => {
            return Err(OidcError::BadIdToken("it names another person".into()));
        }
        (Some(who), _) => who,
        (None, Some(p)) => (p.subject.clone(), p.name.clone()),
        (None, None) => unreachable!("checked above"),
    };
    let refresh_token = match (tokens.refresh_token, previous) {
        (Some(r), _) => r,
        (None, Some(p)) => p.refresh_token.clone(),
        (None, None) => return Err(OidcError::Server("no refresh token".into())),
    };
    Ok(Session {
        subject,
        name,
        access_token: tokens.access_token,
        access_expires_at: now.saturating_add(tokens.expires_in.min(24 * 3600)),
        refresh_token,
        device_key_id: previous.and_then(|p| p.device_key_id.clone()),
    })
}

/// Checks an ID token and returns the subject and a name to show.
fn check_id_token(
    token: &str,
    provider: &Provider,
    config: &Config,
    nonce: Option<&str>,
    now: u64,
) -> Result<(String, String), OidcError> {
    let bad = |why: &str| OidcError::BadIdToken(why.to_owned());
    let claims = jose::verify(token, &provider.keys).map_err(|e| OidcError::BadIdToken(e.to_string()))?;
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    if text("iss") != Some(provider.issuer.as_str()) {
        return Err(bad("another issuer"));
    }
    let audience_ok = match claims.get("aud") {
        Some(Value::String(a)) => *a == config.client_id,
        Some(Value::Array(list)) => {
            list.iter().any(|a| a.as_str() == Some(&config.client_id))
                && (list.len() == 1 || text("azp") == Some(config.client_id.as_str()))
        }
        _ => false,
    };
    if !audience_ok {
        return Err(bad("for another app"));
    }
    let time = |name: &str| claims.get(name).and_then(Value::as_u64);
    if time("exp").is_none_or(|exp| exp + SKEW < now) {
        return Err(bad("expired"));
    }
    if time("iat").is_none_or(|iat| iat > now + SKEW) {
        return Err(bad("issued in the future; check the phone's clock"));
    }
    if let Some(nonce) = nonce
        && text("nonce") != Some(nonce)
    {
        return Err(bad("not from this sign-in"));
    }
    let subject = text("sub").filter(|s| !s.is_empty()).ok_or_else(|| bad("no subject"))?.to_owned();
    let name = text("preferred_username").or_else(|| text("name")).unwrap_or(&subject).to_owned();
    Ok((subject, name))
}

#[cfg(test)]
mod tests;
