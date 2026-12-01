//! An in-memory Halite suite, for tests and the desktop stand-in. Halite ID: discovery, keys, the
//! sign-in page (as [`FakeSuite::authorize`], what the browser would do), the token
//! endpoint with PKCE, rotating refresh tokens with reuse detection, and revocation. It
//! follows the shapes agreed for M2 (resource indicators, ES256 access
//! tokens with `typ: at+jwt`, a revocation endpoint). Halite CI/CD's `/api/v1`: servers,
//! projects and jobs, checking the Bearer token's signature, audience and expiry, with
//! `ETag`s and problem documents.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _};
use serde_json::{Value, json};

use crate::form;
use crate::http::{Method, NetError, Request, Response, Transport};
use crate::jose::b64url;
use crate::oidc::Config;

/// Signs ES256 JWTs with a fresh P-256 key.
pub struct Signer {
    kid: String,
    pair: EcdsaKeyPair,
}

impl Signer {
    /// A signer with a new key.
    ///
    /// # Panics
    /// When the system's random source fails.
    #[must_use]
    pub fn new(kid: &str) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).expect("a key");
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).expect("a key");
        Self { kid: kid.to_owned(), pair }
    }

    /// The public key as a JWKS document.
    #[must_use]
    pub fn jwks(&self) -> Value {
        let point = self.pair.public_key().as_ref();
        json!({"keys": [{
            "kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": self.kid,
            "x": b64url(&point[1..33]), "y": b64url(&point[33..65]),
        }]})
    }

    /// `claims` as a signed JWT.
    ///
    /// # Panics
    /// When signing fails (it doesn't).
    #[must_use]
    pub fn sign(&self, claims: &Value) -> String {
        self.sign_typed(claims, "JWT")
    }

    fn sign_typed(&self, claims: &Value, typ: &str) -> String {
        let header = json!({"alg": "ES256", "kid": self.kid, "typ": typ});
        let input =
            format!("{}.{}", b64url(header.to_string().as_bytes()), b64url(claims.to_string().as_bytes()));
        let signature = self.pair.sign(&SystemRandom::new(), input.as_bytes()).expect("signing");
        format!("{input}.{}", b64url(signature.as_ref()))
    }
}

/// The issuer and endpoints the fake answers on.
pub const ISSUER: &str = "https://halite-id.fake";

/// The configuration for signing in to the fake.
#[must_use]
pub fn config() -> Config {
    Config {
        issuer: ISSUER.into(),
        client_id: "halite-app".into(),
        redirect_uri: format!("{ISSUER}/app/callback"),
        resource: CICD.into(),
    }
}

/// How long the fake's access tokens last, in seconds.
pub const ACCESS_LIFETIME: u64 = 600;

struct Code {
    challenge: String,
    nonce: Option<String>,
    redirect_uri: String,
    resource: String,
    used: bool,
    family: u64,
}

struct Refresh {
    family: u64,
    used: bool,
}

#[derive(Default)]
struct State {
    codes: HashMap<String, Code>,
    refresh: HashMap<String, Refresh>,
    revoked: Vec<u64>,
    families: u64,
    deny_next: bool,
}

/// The CI/CD's data.
struct Cicd {
    servers: Vec<Value>,
    projects: Vec<Value>,
    jobs: Vec<Value>,
    /// Each project's versions, newest first.
    versions: HashMap<String, Vec<Value>>,
    /// Each job's log.
    logs: HashMap<String, String>,
}

impl Cicd {
    fn sample(now: u64) -> Self {
        Self {
            servers: vec![
                json!({"name": "hetzner-vc", "online": true, "agent_version": "1.1.0", "last_seen": now}),
                json!({"name": "ovh-1", "online": true, "agent_version": "1.1.0", "last_seen": now}),
            ],
            projects: vec![
                json!({"name": "vclubroom", "server": "hetzner-vc", "current_version": "1.4.2",
                       "last_deploy": {"job_id": 42, "at": now - 3600, "outcome": "succeeded"}}),
                json!({"name": "halite-id", "server": "ovh-1", "current_version": "0.2.0",
                       "last_deploy": {"job_id": 41, "at": now - 86_400, "outcome": "succeeded"}}),
                json!({"name": "halite-cicd", "server": "ovh-1", "current_version": null, "last_deploy": null}),
            ],
            jobs: vec![
                json!({"id": 43, "project": "halite-id", "kind": "deploy", "version": "0.3.0", "state": "running",
                       "by": "owner", "started_at": now - 20, "finished_at": null}),
                json!({"id": 42, "project": "vclubroom", "kind": "deploy", "version": "1.4.2", "state": "succeeded",
                       "by": "owner", "started_at": now - 3600, "finished_at": now - 3540}),
                json!({"id": 41, "project": "halite-id", "kind": "deploy", "version": "0.2.0", "state": "succeeded",
                       "by": "owner", "started_at": now - 86_400, "finished_at": now - 86_380}),
                json!({"id": 40, "project": "vclubroom", "kind": "rollback", "version": "1.4.1", "state": "failed",
                       "by": "owner", "started_at": now - 90_000, "finished_at": now - 89_990}),
            ],
            versions: HashMap::from([
                (
                    "vclubroom".to_owned(),
                    vec![
                        json!({"version": "2.0.0", "published_at": now - 600, "major_from_current": true}),
                        json!({"version": "1.4.2", "published_at": now - 7200, "major_from_current": false}),
                        json!({"version": "1.4.1", "published_at": now - 200_000, "major_from_current": false}),
                    ],
                ),
                (
                    "halite-id".to_owned(),
                    vec![
                        json!({"version": "0.3.0", "published_at": now - 100, "major_from_current": false}),
                        json!({"version": "0.2.0", "published_at": now - 90_000, "major_from_current": false}),
                    ],
                ),
            ]),
            logs: HashMap::from([
                ("43".to_owned(), "pulling ghcr.io/ensui-dev/halite-id:0.3.0\nstarting\n".to_owned()),
                ("42".to_owned(), "pulling\nstarting\nhealthy\n".to_owned()),
            ]),
        }
    }
}

/// The CI/CD's address in the fake.
pub const CICD: &str = "https://halite-cicd.fake";

/// The fake suite.
pub struct FakeSuite {
    config: Config,
    signer: Signer,
    state: Mutex<State>,
    cicd: Mutex<Cicd>,
    /// API answers sent with a body (not 304s).
    bodies: AtomicU64,
    /// The API refuses access tokens issued before this (unix seconds).
    not_before: AtomicU64,
    now: AtomicU64,
    /// The person who signs in.
    pub login: String,
}

impl Default for FakeSuite {
    fn default() -> Self {
        Self::new()
    }
}

fn random() -> String {
    let mut b = [0u8; 24];
    SystemRandom::new().fill(&mut b).expect("randomness");
    b64url(&b)
}

fn oauth_error(status: u16, error: &str) -> Response {
    Response::json(status, &json!({"error": error}))
}

impl FakeSuite {
    /// A fake with a new key, its clock at the real time.
    #[must_use]
    pub fn new() -> Self {
        let now =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Self {
            config: config(),
            signer: Signer::new("fake-1"),
            state: Mutex::new(State::default()),
            cicd: Mutex::new(Cicd::sample(now)),
            bodies: AtomicU64::new(0),
            not_before: AtomicU64::new(0),
            now: AtomicU64::new(now),
            login: "owner".into(),
        }
    }

    /// The API refuses every access token issued so far (as if they had expired), while
    /// refresh tokens keep working. The clock moves one second.
    pub fn expire_access_tokens(&self) {
        self.advance(1);
        self.not_before.store(self.now(), Ordering::Relaxed);
    }

    /// How many API answers carried a body (polling unchanged lists should add none).
    pub fn api_bodies_sent(&self) -> u64 {
        self.bodies.load(Ordering::Relaxed)
    }

    /// Marks a server's agent connected or not.
    pub fn set_server_online(&self, name: &str, online: bool) {
        let mut c = self.cicd.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for server in &mut c.servers {
            if server["name"] == name {
                server["online"] = json!(online);
            }
        }
    }

    /// Ends a running job: `state` (e.g. `succeeded`), with `log` appended.
    pub fn finish_job(&self, id: &str, state: &str, log: &str) {
        let now = self.now();
        let mut c = self.cicd.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for job in &mut c.jobs {
            if job["id"].to_string().trim_matches('"') == id {
                job["state"] = json!(state);
                job["finished_at"] = json!(now);
            }
        }
        c.logs.entry(id.to_owned()).or_default().push_str(log);
    }

    fn api(&self, r: &Request, path: &str) -> Response {
        let problem = |status: u16, code: &str, detail: &str| {
            let mut response = Response::json(
                status,
                &json!({"type": "about:blank", "title": detail, "status": status, "detail": detail, "code": code}),
            );
            response.headers = vec![("content-type".into(), "application/problem+json".into())];
            if code == "invalid_token" {
                response.headers.push(("www-authenticate".into(), r#"Bearer error="invalid_token""#.into()));
            }
            response
        };
        let token = r
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .and_then(|(_, v)| v.strip_prefix("Bearer "));
        let keys = crate::jose::Keys::from_jwks(&self.signer.jwks());
        let claims = token.and_then(|t| crate::jose::verify(t, &keys).ok());
        let valid = claims.is_some_and(|c| {
            c["aud"] == self.config.resource
                && c["exp"].as_u64().is_some_and(|exp| exp > self.now())
                && c["iat"].as_u64().is_some_and(|iat| iat >= self.not_before.load(Ordering::Relaxed))
        });
        if !valid {
            return problem(401, "invalid_token", "Sign in again.");
        }
        let c = self.cicd.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let job_id = |j: &Value| j["id"].to_string().trim_matches('"').to_owned();
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let body = match (r.method, segments.as_slice()) {
            (Method::Get, ["servers"]) => json!(c.servers),
            (Method::Get, ["projects"]) => json!(c.projects),
            (Method::Get, ["jobs"]) => json!({"items": c.jobs, "next": null}),
            (Method::Get, ["projects", name]) => {
                let name = form::parse_pairs(&format!("n={name}"))
                    .and_then(|p| p.into_iter().next())
                    .map(|(_, v)| v);
                let Some(project) = c
                    .projects
                    .iter()
                    .find(|p| Some(p["name"].as_str().unwrap_or_default()) == name.as_deref())
                else {
                    return problem(404, "not_found", "There's no such project.");
                };
                let name = name.unwrap_or_default();
                let mut detail = project.clone();
                detail["versions"] = json!(c.versions.get(&name).cloned().unwrap_or_default());
                detail["history"] =
                    json!(c.jobs.iter().filter(|j| j["project"] == name.as_str()).collect::<Vec<_>>());
                detail
            }
            (Method::Get, ["jobs", id]) => match c.jobs.iter().find(|j| job_id(j) == *id) {
                Some(j) => j.clone(),
                None => return problem(404, "not_found", "There's no such job."),
            },
            (Method::Get, ["jobs", id, "log"]) => {
                let Some(job) = c.jobs.iter().find(|j| job_id(j) == *id) else {
                    return problem(404, "not_found", "There's no such job.");
                };
                let after: usize = query.strip_prefix("after=").and_then(|a| a.parse().ok()).unwrap_or(0);
                let log = c.logs.get(*id).map_or("", String::as_str);
                let text = log.get(after.min(log.len())..).unwrap_or_default();
                let done = !matches!(job["state"].as_str(), Some("sent" | "running"));
                json!({"offset": log.len(), "text": text, "done": done})
            }
            _ => return problem(404, "not_found", "There's nothing here."),
        };
        let text = body.to_string();
        let etag = format!("\"{}\"", b64url(&digest(&SHA256, text.as_bytes()).as_ref()[..12]));
        let unchanged = r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("if-none-match") && *v == etag);
        if unchanged {
            return Response { status: 304, headers: vec![("etag".into(), etag)], body: Vec::new() };
        }
        self.bodies.fetch_add(1, Ordering::Relaxed);
        let mut response = Response::json(200, &body);
        response.headers.push(("etag".into(), etag));
        response
    }

    /// The fake's clock (unix seconds).
    pub fn now(&self) -> u64 {
        self.now.load(Ordering::Relaxed)
    }

    /// Moves the fake's clock forward.
    pub fn advance(&self, seconds: u64) {
        self.now.fetch_add(seconds, Ordering::Relaxed);
    }

    /// The next sign-in is declined, as if the person pressed Cancel.
    pub fn deny_next(&self) {
        self.lock().deny_next = true;
    }

    /// Ends every sign-in, as an admin disabling the account would.
    pub fn revoke_everything(&self) {
        let mut s = self.lock();
        let all: Vec<u64> = (1..=s.families).collect();
        s.revoked.extend(all);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// What the browser does with the sign-in URL: the person signs in, and Halite ID sends
    /// the browser to the redirect URI. Returns that URL.
    ///
    /// # Errors
    /// What Halite ID would show on its own page (no redirect): an unknown app or a
    /// redirect URI that isn't registered.
    pub fn authorize(&self, url: &str) -> Result<String, String> {
        let query = url.strip_prefix(&format!("{ISSUER}/authorize?")).ok_or("not the sign-in page")?;
        let pairs = form::parse_pairs(query).ok_or("a broken URL")?;
        let field = |n: &str| pairs.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        if field("client_id").as_deref() != Some(self.config.client_id.as_str()) {
            return Err("unknown app".into());
        }
        let redirect = field("redirect_uri").ok_or("no redirect")?;
        if redirect != self.config.redirect_uri {
            return Err("that redirect URI isn't registered".into());
        }
        let state = field("state").unwrap_or_default();
        let back = |pairs: &[(&str, &str)]| {
            let mut all = pairs.to_vec();
            all.push(("state", &state));
            all.push(("iss", ISSUER));
            format!("{redirect}?{}", form::encode_pairs(&all))
        };
        let mut s = self.lock();
        if std::mem::take(&mut s.deny_next) {
            return Ok(back(&[("error", "access_denied"), ("error_description", "You declined.")]));
        }
        if field("response_type").as_deref() != Some("code")
            || field("code_challenge_method").as_deref() != Some("S256")
        {
            return Ok(back(&[("error", "invalid_request")]));
        }
        let resource = field("resource").unwrap_or_default();
        if resource != self.config.resource {
            return Ok(back(&[("error", "invalid_target")]));
        }
        let code = random();
        s.families += 1;
        let family = s.families;
        s.codes.insert(
            code.clone(),
            Code {
                challenge: field("code_challenge").unwrap_or_default(),
                nonce: field("nonce"),
                redirect_uri: redirect.clone(),
                resource,
                used: false,
                family,
            },
        );
        Ok(back(&[("code", &code)]))
    }

    fn tokens(&self, s: &mut State, family: u64, nonce: Option<&str>, resource: &str) -> Response {
        let now = self.now();
        let access = self.signer.sign_typed(
            &json!({
                "iss": ISSUER, "sub": "user-1", "aud": resource, "client_id": self.config.client_id,
                "exp": now + ACCESS_LIFETIME, "iat": now, "jti": random(), "scope": "openid profile",
                "auth_time": now, "amr": ["pwd", "otp"], "roles": ["deployer"],
            }),
            "at+jwt",
        );
        let mut id = json!({
            "iss": ISSUER, "sub": "user-1", "aud": self.config.client_id, "exp": now + ACCESS_LIFETIME,
            "iat": now, "preferred_username": self.login,
        });
        if let Some(n) = nonce {
            id["nonce"] = json!(n);
        }
        let refresh = format!("hrt_{}", random());
        s.refresh.insert(refresh.clone(), Refresh { family, used: false });
        Response::json(
            200,
            &json!({
                "access_token": access, "token_type": "Bearer", "expires_in": ACCESS_LIFETIME,
                "refresh_token": refresh, "id_token": self.signer.sign(&id), "scope": "openid profile",
            }),
        )
    }

    fn token_endpoint(&self, r: &Request) -> Response {
        if r.form_field("client_id").as_deref() != Some(self.config.client_id.as_str()) {
            return oauth_error(401, "invalid_client");
        }
        let mut s = self.lock();
        match r.form_field("grant_type").as_deref() {
            Some("authorization_code") => {
                let code = r.form_field("code").unwrap_or_default();
                let Some(c) = s.codes.get_mut(&code) else { return oauth_error(400, "invalid_grant") };
                if std::mem::replace(&mut c.used, true) {
                    let family = c.family;
                    s.revoked.push(family);
                    return oauth_error(400, "invalid_grant");
                }
                let verifier = r.form_field("code_verifier").unwrap_or_default();
                if b64url(digest(&SHA256, verifier.as_bytes()).as_ref()) != c.challenge
                    || r.form_field("redirect_uri").as_deref() != Some(c.redirect_uri.as_str())
                {
                    return oauth_error(400, "invalid_grant");
                }
                if r.form_field("resource").as_deref() != Some(c.resource.as_str()) {
                    return oauth_error(400, "invalid_target");
                }
                let (family, nonce, resource) = (c.family, c.nonce.clone(), c.resource.clone());
                self.tokens(&mut s, family, nonce.as_deref(), &resource)
            }
            Some("refresh_token") => {
                let token = r.form_field("refresh_token").unwrap_or_default();
                let Some(t) = s.refresh.get_mut(&token) else { return oauth_error(400, "invalid_grant") };
                let family = t.family;
                if std::mem::replace(&mut t.used, true) {
                    s.revoked.push(family);
                    return oauth_error(400, "invalid_grant");
                }
                if s.revoked.contains(&family) {
                    return oauth_error(400, "invalid_grant");
                }
                let resource = r.form_field("resource").unwrap_or_default();
                if resource != self.config.resource {
                    return oauth_error(400, "invalid_target");
                }
                self.tokens(&mut s, family, None, &resource)
            }
            _ => oauth_error(400, "unsupported_grant_type"),
        }
    }

    /// How many sign-ins have been revoked (each counted once).
    pub fn revoked_count(&self) -> usize {
        let s = self.lock();
        let mut families = s.revoked.clone();
        families.sort_unstable();
        families.dedup();
        families.len()
    }

    /// Whether the sign-in a refresh token belongs to has been revoked.
    pub fn is_revoked(&self, refresh_token: &str) -> bool {
        let s = self.lock();
        s.refresh.get(refresh_token).is_some_and(|t| s.revoked.contains(&t.family))
    }
}

impl Transport for FakeSuite {
    fn send(&self, r: &Request) -> Result<Response, NetError> {
        if let Some(path) = r.url.strip_prefix(CICD).and_then(|p| p.strip_prefix("/api/v1")) {
            return Ok(self.api(r, path));
        }
        let path = r.url.strip_prefix(ISSUER).ok_or_else(|| NetError::Unreachable("unknown host".into()))?;
        Ok(match (r.method, path) {
            (Method::Get, "/.well-known/openid-configuration") => Response::json(
                200,
                &json!({
                    "issuer": ISSUER,
                    "authorization_endpoint": format!("{ISSUER}/authorize"),
                    "token_endpoint": format!("{ISSUER}/token"),
                    "revocation_endpoint": format!("{ISSUER}/revoke"),
                    "jwks_uri": format!("{ISSUER}/jwks"),
                }),
            ),
            (Method::Get, "/jwks") => Response::json(200, &self.signer.jwks()),
            (Method::Post, "/token") => self.token_endpoint(r),
            (Method::Post, "/revoke") => {
                let token = r.form_field("token").unwrap_or_default();
                let mut s = self.lock();
                if let Some(family) = s.refresh.get(&token).map(|t| t.family) {
                    s.revoked.push(family);
                }
                Response::json(200, &json!({}))
            }
            _ => oauth_error(404, "not_found"),
        })
    }
}
