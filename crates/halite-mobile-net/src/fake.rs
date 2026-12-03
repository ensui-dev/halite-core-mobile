//! An in-memory Halite suite, for tests and the desktop stand-in. Halite ID: discovery, keys, the
//! sign-in page (as [`FakeSuite::authorize`], what the browser would do), the token
//! endpoint with PKCE, rotating refresh tokens with reuse detection, and revocation. It
//! follows the shapes agreed for M2 (resource indicators, ES256 access
//! tokens with `typ: at+jwt`, a revocation endpoint). Halite Deploy's `/api/v1`: servers,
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
        client_id: "halite-deploy-android".into(),
        redirect_uri: format!("{ISSUER}/app/deploy/callback"),
        resource: DEPLOY.into(),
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
    /// Why each revoked sign-in ended, when Halite ID says (sent as `reason`).
    reasons: HashMap<u64, &'static str>,
    families: u64,
    deny_next: bool,
}

/// A registered device key.
struct FakeKey {
    /// The raw P-256 point.
    point: Vec<u8>,
    name: String,
    created_at: u64,
    last_used_at: Option<u64>,
}

/// Halite Deploy's data.
struct Deploy {
    /// Registered device keys by id.
    device_keys: HashMap<String, FakeKey>,
    /// Unused nonces, with when they expire.
    nonces: HashMap<String, u64>,
    /// Answers already given, by device key and idempotency key, with the request body.
    done: HashMap<String, (Vec<u8>, Response)>,
    next_job: u64,
    servers: Vec<Value>,
    projects: Vec<Value>,
    jobs: Vec<Value>,
    /// Each project's versions, newest first.
    versions: HashMap<String, Vec<Value>>,
    /// Each job's log.
    logs: HashMap<String, String>,
}

impl Deploy {
    fn sample(now: u64) -> Self {
        Self {
            device_keys: HashMap::new(),
            nonces: HashMap::new(),
            done: HashMap::new(),
            next_job: 44,
            servers: vec![
                json!({"name": "hetzner-vc", "online": true, "agent_version": "1.1.0", "last_seen": now}),
                json!({"name": "ovh-1", "online": true, "agent_version": "1.1.0", "last_seen": now}),
            ],
            projects: vec![
                json!({"name": "vclubroom", "server": "hetzner-vc", "current_version": "v1.4.2",
                       "last_deploy": {"job_id": 42, "at": now - 3600, "outcome": "succeeded"}}),
                json!({"name": "halite-id", "server": "ovh-1", "current_version": "v0.2.0",
                       "last_deploy": {"job_id": 41, "at": now - 86_400, "outcome": "succeeded"}}),
                json!({"name": "halite-deploy", "server": "ovh-1", "current_version": null, "last_deploy": null}),
            ],
            jobs: vec![
                json!({"id": 43, "project": "halite-id", "kind": "deploy", "version": "v0.3.0", "state": "running",
                       "by": "owner", "started_at": now - 20, "finished_at": null, "message": null}),
                json!({"id": 42, "project": "vclubroom", "kind": "deploy", "version": "v1.4.2", "state": "succeeded",
                       "by": "owner", "started_at": now - 3600, "finished_at": now - 3540, "message": null}),
                json!({"id": 41, "project": "halite-id", "kind": "deploy", "version": "v0.2.0", "state": "succeeded",
                       "by": "owner", "started_at": now - 86_400, "finished_at": now - 86_380, "message": null}),
                json!({"id": 40, "project": "vclubroom", "kind": "rollback", "version": "v1.4.1", "state": "failed",
                       "by": "owner", "started_at": now - 90_000, "finished_at": now - 89_990, "message": "The health check failed."}),
            ],
            versions: HashMap::from([
                (
                    "vclubroom".to_owned(),
                    vec![
                        json!({"version": "v2.0.0", "published_at": null, "major_from_current": true}),
                        json!({"version": "v1.4.2", "published_at": null, "major_from_current": false}),
                        json!({"version": "v1.4.1", "published_at": null, "major_from_current": false}),
                    ],
                ),
                (
                    "halite-id".to_owned(),
                    vec![
                        json!({"version": "v0.3.0", "published_at": null, "major_from_current": false}),
                        json!({"version": "v0.2.0", "published_at": null, "major_from_current": false}),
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

/// Halite Deploy's address in the fake.
pub const DEPLOY: &str = "https://halite-deploy.fake";

/// The fake suite.
pub struct FakeSuite {
    config: Config,
    signer: Signer,
    state: Mutex<State>,
    deploy: Mutex<Deploy>,
    /// API answers sent with a body (not 304s).
    bodies: AtomicU64,
    /// The API refuses access tokens issued before this (unix seconds).
    not_before: AtomicU64,
    now: AtomicU64,
    /// The person who signs in.
    pub login: String,
    /// Their roles in Halite Deploy (in the access token).
    roles: Mutex<Vec<String>>,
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
            deploy: Mutex::new(Deploy::sample(now)),
            bodies: AtomicU64::new(0),
            not_before: AtomicU64::new(0),
            now: AtomicU64::new(now),
            login: "owner".into(),
            roles: Mutex::new(vec!["deployer".into()]),
        }
    }

    /// The API refuses every access token issued so far (as if they had expired), while
    /// refresh tokens keep working. The clock moves one second.
    pub fn expire_access_tokens(&self) {
        self.advance(1);
        self.not_before.store(self.now(), Ordering::Relaxed);
    }

    /// Sets the person's roles in Halite Deploy for tokens issued from now on.
    pub fn set_roles(&self, roles: &[&str]) {
        *self.roles.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            roles.iter().map(|r| (*r).to_owned()).collect();
    }

    fn roles(&self) -> Vec<String> {
        self.roles.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The agent loses contact during a job: it's `lost` (unfinished; an admin may abandon it).
    pub fn lose_job(&self, id: &str) {
        let mut c = self.deploy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for job in &mut c.jobs {
            if job["id"].to_string().trim_matches('"') == id {
                job["state"] = json!("lost");
            }
        }
    }

    /// How many device keys are registered.
    pub fn device_key_count(&self) -> usize {
        self.deploy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).device_keys.len()
    }

    /// Removes a device key, as the person would on the web account page.
    pub fn remove_device_key(&self, key_id: &str) {
        self.deploy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).device_keys.remove(key_id);
    }

    /// How many API answers carried a body (polling unchanged lists should add none).
    pub fn api_bodies_sent(&self) -> u64 {
        self.bodies.load(Ordering::Relaxed)
    }

    /// Marks a server's agent connected or not.
    pub fn set_server_online(&self, name: &str, online: bool) {
        let mut c = self.deploy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for server in &mut c.servers {
            if server["name"] == name {
                server["online"] = json!(online);
            }
        }
    }

    /// POSTs and DELETEs: device keys, nonces and the signed actions.
    #[allow(clippy::too_many_lines)] // One fake server route after another.
    fn api_write(&self, r: &Request, path: &str, claims: &Value, c: &mut Deploy) -> Response {
        let now = self.now();
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let body: Value =
            r.body.as_ref().and_then(|(_, b)| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
        match (r.method, segments.as_slice()) {
            (Method::Post, ["nonce"]) => {
                let nonce = random();
                c.nonces.insert(nonce.clone(), now + 60);
                return Response::json(200, &json!({"nonce": nonce, "expires_at": now + 60}));
            }
            (Method::Post, ["device-keys"]) => {
                if claims["auth_time"].as_u64().is_none_or(|t| t + 300 < now) {
                    return api_problem(401, "reauthentication_required", "Sign in again to add this phone.");
                }
                let spki =
                    body["public_key"].as_str().and_then(crate::jose::b64url_decode).unwrap_or_default();
                // A P-256 SubjectPublicKeyInfo: a fixed 26-byte header, then the point.
                if spki.len() != 91 || spki[26] != 4 {
                    return api_problem(400, "validation", "That isn't a P-256 public key.");
                }
                let id = format!("dk_{}", random());
                let name = body["name"].as_str().unwrap_or_default().to_owned();
                c.device_keys.insert(
                    id.clone(),
                    FakeKey { point: spki[26..].to_vec(), name, created_at: now, last_used_at: None },
                );
                return Response::json(201, &json!({"key_id": id}));
            }
            (Method::Delete, ["device-keys", id]) => {
                return if c.device_keys.remove(*id).is_some() {
                    Response::json(200, &json!({}))
                } else {
                    api_problem(404, "not_found", "There's no such key.")
                };
            }
            _ => {}
        }
        // The signed actions.
        let header =
            |name: &str| r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        let (Some(key_id), Some(nonce), Some(signature)) =
            (header("halite-device-key"), header("halite-nonce"), header("halite-signature"))
        else {
            return api_problem(401, "device_signature_required", "Confirm on your phone.");
        };
        let Some(point) = c.device_keys.get(&key_id).map(|k| k.point.clone()) else {
            return api_problem(401, "unknown_device_key", "This phone's key isn't registered.");
        };
        if c.nonces.remove(&nonce).is_none_or(|expires| expires < now) {
            return api_problem(401, "nonce_expired", "That took too long. Try again.");
        }
        let full_path = format!("/api/v1{path}");
        let raw_body = r.body.as_ref().map_or(&[][..], |(_, b)| b.as_slice());
        let input = crate::api::signing_input(
            "POST",
            &full_path,
            raw_body,
            &nonce,
            &key_id,
            claims["jti"].as_str().unwrap_or_default(),
        );
        let signature = crate::jose::b64url_decode(&signature).unwrap_or_default();
        if ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, &point)
            .verify(&input, &signature)
            .is_err()
        {
            return api_problem(401, "bad_signature", "The confirmation didn't check out.");
        }
        if let Some(k) = c.device_keys.get_mut(&key_id) {
            k.last_used_at = Some(now);
        }
        // Idempotency keys count per device key (and so per person), as in Halite Deploy; checked
        // after the signature, so a retry needs a fresh nonce and signature.
        let Some(idem) = header("idempotency-key") else {
            return api_problem(400, "idempotency_key_required", "An idempotency key is required.");
        };
        let done_key = format!("{key_id} {idem}");
        if let Some((earlier_body, earlier)) = c.done.get(&done_key) {
            return if earlier_body.as_slice() == raw_body {
                earlier.clone()
            } else {
                api_problem(
                    422,
                    "idempotency_key_reused",
                    "That idempotency key was used for another request.",
                )
            };
        }
        let response = match (r.method, segments.as_slice()) {
            (Method::Post, [_, project, kind @ ("deploy" | "rollback")]) => {
                let version = body["version"].as_str().unwrap_or_default().to_owned();
                let known = c
                    .versions
                    .get(*project)
                    .and_then(|vs| vs.iter().find(|v| v["version"] == version.as_str()));
                match known {
                    None => api_problem(400, "validation", "There's no such version."),
                    Some(v) if v["major_from_current"] == true && body["confirm_major"] != true => {
                        api_problem(409, "major_confirmation_required", "Confirm the major-version change.")
                    }
                    Some(_)
                        if c.jobs.iter().any(|j| {
                            j["project"] == *project
                                && matches!(j["state"].as_str(), Some("sent" | "running" | "lost"))
                        }) =>
                    {
                        api_problem(409, "conflict", "A job is already running for this project.")
                    }
                    Some(_)
                        if *kind == "rollback"
                            && rollback_target(c, project).as_deref() != Some(version.as_str()) =>
                    {
                        let target = rollback_target(c, project).unwrap_or_else(|| "nothing".into());
                        api_problem(
                            409,
                            "rollback_target_changed",
                            &format!("A rollback now returns to {target}."),
                        )
                    }
                    Some(_) => {
                        let id = c.next_job;
                        c.next_job += 1;
                        let job = json!({"id": id, "project": project, "kind": kind, "version": version,
                               "state": "running", "by": self.login, "started_at": now, "finished_at": null,
                               "message": null});
                        c.jobs.insert(0, job.clone());
                        c.logs.insert(id.to_string(), "queued\n".into());
                        Response::json(202, &job)
                    }
                }
            }
            (Method::Post, ["jobs", id, "abandon"]) => {
                let admin = claims["roles"].as_array().is_some_and(|r| r.iter().any(|r| r == "admin"));
                match c.jobs.iter_mut().find(|j| j["id"].to_string().trim_matches('"') == *id) {
                    None => api_problem(404, "not_found", "There's no such job."),
                    Some(_) if !admin => {
                        api_problem(403, "insufficient_role", "Only an admin can abandon a job.")
                    }
                    Some(j) if j["state"] == "lost" => {
                        j["state"] = json!("failed");
                        j["finished_at"] = json!(now);
                        j["message"] = json!("Abandoned.");
                        Response::json(200, j)
                    }
                    Some(_) => {
                        api_problem(409, "conflict", "Only a job whose agent lost contact can be abandoned.")
                    }
                }
            }
            _ => api_problem(404, "not_found", "There's nothing here."),
        };
        c.done.insert(done_key, (raw_body.to_vec(), response.clone()));
        response
    }

    /// Ends a running job: `state` (e.g. `succeeded`), with `log` appended.
    pub fn finish_job(&self, id: &str, state: &str, log: &str) {
        let now = self.now();
        let mut c = self.deploy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for job in &mut c.jobs {
            if job["id"].to_string().trim_matches('"') == id {
                job["state"] = json!(state);
                job["finished_at"] = json!(now);
            }
        }
        c.logs.entry(id.to_owned()).or_default().push_str(log);
        // A successful deploy or rollback is now what runs.
        if state == "succeeded"
            && let Some(job) = c.jobs.iter().find(|j| j["id"].to_string().trim_matches('"') == id).cloned()
        {
            for p in &mut c.projects {
                if p["name"] == job["project"] {
                    p["current_version"] = job["version"].clone();
                }
            }
        }
    }

    fn api(&self, r: &Request, path: &str) -> Response {
        let problem = api_problem;
        let token = r
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
            .and_then(|(_, v)| v.strip_prefix("Bearer "));
        let keys = crate::jose::Keys::from_jwks(&self.signer.jwks());
        let claims = token.and_then(|t| crate::jose::verify(t, &keys).ok());
        let valid = claims.as_ref().is_some_and(|c| {
            c["aud"] == self.config.resource
                && c["exp"].as_u64().is_some_and(|exp| exp > self.now())
                && c["iat"].as_u64().is_some_and(|iat| iat >= self.not_before.load(Ordering::Relaxed))
        });
        if !valid {
            return problem(401, "invalid_token", "Sign in again.");
        }
        let mut c = self.deploy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if r.method != Method::Get {
            return self.api_write(r, path, claims.as_ref().unwrap_or(&Value::Null), &mut c);
        }
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let job_id = |j: &Value| j["id"].to_string().trim_matches('"').to_owned();
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let body = match (r.method, segments.as_slice()) {
            (Method::Get, ["servers"]) => json!(c.servers),
            (Method::Get, ["projects"]) => json!(c.projects),
            (Method::Get, ["jobs"]) => json!({"items": c.jobs, "next": null}),
            (Method::Get, ["device-keys"]) => {
                let mut keys: Vec<(&String, &FakeKey)> = c.device_keys.iter().collect();
                keys.sort_by(|a, b| b.1.created_at.cmp(&a.1.created_at).then_with(|| b.0.cmp(a.0)));
                json!(keys.iter().map(|(id, k)| json!({
                    "key_id": id, "name": k.name, "created_at": k.created_at, "last_used_at": k.last_used_at,
                })).collect::<Vec<_>>())
            }
            // Only the key's owner may read it; the fake has one person, so any key is theirs.
            (Method::Get, ["device-keys", id]) => match c.device_keys.get(*id) {
                Some(k) => json!({
                    "key_id": id, "name": k.name, "created_at": k.created_at, "last_used_at": k.last_used_at,
                }),
                None => return problem(404, "not_found", "There's no such key."),
            },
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

    /// Ends every sign-in without saying why (as Halite ID did before reasons).
    pub fn revoke_everything(&self) {
        let mut s = self.lock();
        let all: Vec<u64> = (1..=s.families).collect();
        s.revoked.extend(all);
    }

    /// Ends every sign-in for `reason` (`password_changed`, `account_disabled`, …), as a
    /// password change or an admin would. Device keys stay registered.
    pub fn revoke_everything_because(&self, reason: &'static str) {
        let mut s = self.lock();
        for family in 1..=s.families {
            s.revoked.push(family);
            s.reasons.insert(family, reason);
        }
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
                "auth_time": now, "amr": ["pwd", "otp"], "roles": self.roles(),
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
                    return match s.reasons.get(&family) {
                        Some(reason) => Response::json(
                            400,
                            &json!({"error": "invalid_grant", "error_description": "the sign-in ended", "reason": reason}),
                        ),
                        None => oauth_error(400, "invalid_grant"),
                    };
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

/// The version a rollback of `project` would go to: the one after the live one.
fn rollback_target(c: &Deploy, project: &str) -> Option<String> {
    let live = c.projects.iter().find(|p| p["name"] == project)?["current_version"].as_str()?.to_owned();
    let versions = c.versions.get(project)?;
    let at = versions.iter().position(|v| v["version"] == live.as_str())?;
    versions.get(at + 1)?["version"].as_str().map(str::to_owned)
}

/// A problem document (RFC 9457) as Halite Deploy sends it.
fn api_problem(status: u16, code: &str, detail: &str) -> Response {
    let mut response = Response::json(
        status,
        &json!({"type": "about:blank", "title": detail, "status": status, "detail": detail, "code": code}),
    );
    response.headers = vec![("content-type".into(), "application/problem+json".into())];
    if code == "invalid_token" {
        response.headers.push(("www-authenticate".into(), r#"Bearer error="invalid_token""#.into()));
    }
    response
}

/// A phone's device key for tests: a P-256 key that signs like Android's
/// `SHA256withECDSA` (DER signatures).
pub struct DeviceKey(ring::signature::EcdsaKeyPair);

impl Default for DeviceKey {
    fn default() -> Self {
        Self::new()
    }
}

impl DeviceKey {
    /// A new key.
    ///
    /// # Panics
    /// When the system's random source fails.
    #[must_use]
    pub fn new() -> Self {
        let rng = SystemRandom::new();
        let alg = &ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING;
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(alg, &rng).expect("a key");
        Self(EcdsaKeyPair::from_pkcs8(alg, pkcs8.as_ref(), &rng).expect("a key"))
    }

    /// The public key as SubjectPublicKeyInfo DER.
    #[must_use]
    pub fn spki(&self) -> Vec<u8> {
        let mut out = P256_SPKI_HEADER.to_vec();
        out.extend_from_slice(self.0.public_key().as_ref());
        out
    }

    /// A DER signature of `input`.
    ///
    /// # Panics
    /// When signing fails (it doesn't).
    #[must_use]
    pub fn sign(&self, input: &[u8]) -> Vec<u8> {
        self.0.sign(&SystemRandom::new(), input).expect("signing").as_ref().to_vec()
    }
}

/// The DER header of a P-256 SubjectPublicKeyInfo, before the 65-byte point.
pub const P256_SPKI_HEADER: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86,
    0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

impl Transport for FakeSuite {
    fn send(&self, r: &Request) -> Result<Response, NetError> {
        if let Some(path) = r.url.strip_prefix(DEPLOY).and_then(|p| p.strip_prefix("/api/v1")) {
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
