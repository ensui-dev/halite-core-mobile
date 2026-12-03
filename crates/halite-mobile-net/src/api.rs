//! Halite Deploy's JSON API (`/api/v1`), as agreed for M2 (suite decisions D39–D42): servers,
//! projects and jobs, with a Bearer access token from Halite ID. GETs carry the last
//! `ETag`, so polling an unchanged list costs a `304` and no body. Errors are RFC 9457
//! problem documents with a `code` the app acts on.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

use crate::http::{Method, NetError, Request, Transport};

/// A server running the Halite Deploy agent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Server {
    /// Its name.
    pub name: String,
    /// Whether its agent is connected.
    pub online: bool,
    /// The agent's version.
    #[serde(default)]
    pub agent_version: Option<String>,
    /// When the agent was last heard from (unix seconds).
    #[serde(default)]
    pub last_seen: Option<u64>,
}

/// A project's latest deploy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LastDeploy {
    /// The job.
    #[serde(deserialize_with = "id")]
    pub job_id: String,
    /// When it started (unix seconds).
    pub at: u64,
    /// How it ended (or `running`).
    pub outcome: String,
}

/// A deployed project.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Project {
    /// Its name.
    pub name: String,
    /// The server it runs on.
    pub server: String,
    /// The version running.
    #[serde(default)]
    pub current_version: Option<String>,
    /// Its latest deploy.
    #[serde(default)]
    pub last_deploy: Option<LastDeploy>,
}

/// A registered device key, as [`Api::device_key`] reads it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DeviceKeyInfo {
    /// The key's id.
    pub key_id: String,
    /// The phone's name, given when it was registered.
    pub name: String,
    /// When it was registered (Unix seconds).
    pub created_at: u64,
    /// When it last signed an action (Unix seconds); never when `None`.
    pub last_used_at: Option<u64>,
}

/// A deploy or rollback.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Job {
    /// Its id.
    #[serde(deserialize_with = "id")]
    pub id: String,
    /// The project.
    pub project: String,
    /// `deploy` or `rollback`.
    pub kind: String,
    /// The version deployed.
    pub version: String,
    /// Halite Deploy's state: `sent`, `running`, `lost` (the agent lost contact mid-job; not
    /// finished), `succeeded`, `failed`, `rejected` or `broken`. See [`JobPhase`].
    pub state: String,
    /// Who started it.
    pub by: String,
    /// When it started (unix seconds).
    pub started_at: u64,
    /// When it ended.
    #[serde(default)]
    pub finished_at: Option<u64>,
    /// Halite Deploy's note about it (why it failed, …), if any.
    #[serde(default)]
    pub message: Option<String>,
}

/// What a job's state means for the person looking at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobPhase {
    /// Sent to the server's agent, or running.
    Running,
    /// The agent lost contact mid-job: unknown outcome, still counted as unfinished. An
    /// admin can abandon it.
    Lost,
    /// Done.
    Succeeded,
    /// Failed, refused (`rejected`) or impossible (`broken`).
    Failed,
}

impl Job {
    /// What the state means.
    #[must_use]
    pub fn phase(&self) -> JobPhase {
        match self.state.as_str() {
            "succeeded" => JobPhase::Succeeded,
            "lost" => JobPhase::Lost,
            "failed" | "rejected" | "broken" => JobPhase::Failed,
            _ => JobPhase::Running,
        }
    }

    /// Whether this person may abandon it: Halite Deploy allows it for admins, on lost jobs only.
    #[must_use]
    pub fn can_abandon(&self, is_admin: bool) -> bool {
        is_admin && self.phase() == JobPhase::Lost
    }
}

/// A page of jobs, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct JobPage {
    /// The jobs.
    pub items: Vec<Job>,
    /// The cursor for the next page, if any.
    #[serde(default)]
    pub next: Option<String>,
}

/// A version that can be deployed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Version {
    /// The version.
    pub version: String,
    /// When it was published (unix seconds).
    #[serde(default)]
    pub published_at: Option<u64>,
    /// Whether deploying it changes the major version from the one running.
    #[serde(default)]
    pub major_from_current: bool,
}

/// A project with its versions and recent jobs.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProjectDetail {
    /// The project.
    #[serde(flatten)]
    pub project: Project,
    /// The versions that can be deployed, newest first.
    #[serde(default)]
    pub versions: Vec<Version>,
    /// The latest jobs, newest first.
    #[serde(default)]
    pub history: Vec<Job>,
}

/// A piece of a job's log.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LogChunk {
    /// Where the next piece starts (bytes); ask with `after` set to it.
    pub offset: u64,
    /// The text since the offset asked for.
    pub text: String,
    /// The job has ended: no more text will come.
    pub done: bool,
}

/// Something that changes a server, so it needs the device key's signature (decision D40).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Deploy `version` of `project`.
    Deploy {
        /// The project.
        project: String,
        /// The version.
        version: String,
        /// The person confirmed a major-version change.
        confirm_major: bool,
    },
    /// Roll `project` back to `version`.
    Rollback {
        /// The project.
        project: String,
        /// The version.
        version: String,
        /// The person confirmed a major-version change.
        confirm_major: bool,
    },
    /// Give up on a job that's stuck.
    Abandon {
        /// The job.
        job: String,
    },
}

impl Action {
    /// The request's path under the API's base and its JSON body.
    fn path_and_body(&self) -> (String, Vec<u8>) {
        let enc = crate::form::encode;
        match self {
            Self::Deploy { project, version, confirm_major } => (
                format!("/projects/{}/deploy", enc(project)),
                serde_json::json!({"version": version, "confirm_major": confirm_major})
                    .to_string()
                    .into_bytes(),
            ),
            Self::Rollback { project, version, confirm_major } => (
                format!("/projects/{}/rollback", enc(project)),
                serde_json::json!({"version": version, "confirm_major": confirm_major})
                    .to_string()
                    .into_bytes(),
            ),
            Self::Abandon { job } => (format!("/jobs/{}/abandon", enc(job)), Vec::new()),
        }
    }
}

/// What the device key signs for a request: the agreed `halite-signed-request-v1` lines
/// joined by `\n`: the method, the path (with query) as the server sees it, the body's
/// SHA-256 (base64url), the server's nonce, the key's id and the access token's `jti`
/// (which ties the signature to this sign-in).
#[must_use]
pub fn signing_input(method: &str, path: &str, body: &[u8], nonce: &str, key_id: &str, jti: &str) -> Vec<u8> {
    let body_hash = crate::jose::b64url(ring::digest::digest(&ring::digest::SHA256, body).as_ref());
    ["halite-signed-request-v1", method, path, &body_hash, nonce, key_id, jti].join("\n").into_bytes()
}

/// A signed action, ready to send once the device key has signed [`Prepared::input`].
#[derive(Debug, Clone)]
pub struct Prepared {
    /// What is being done.
    pub action: Action,
    /// The server's one-time nonce.
    pub nonce: String,
    /// The bytes to sign.
    pub input: Vec<u8>,
    /// Sent again with a retry, so the server does it once.
    pub idempotency_key: String,
}

/// A new random idempotency key (UUID version 4 format).
#[must_use]
pub fn idempotency_key() -> String {
    use ring::rand::SecureRandom as _;
    let mut b = [0u8; 16];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = b.iter().fold(String::with_capacity(32), |mut h, x| {
        use std::fmt::Write as _;
        let _ = write!(h, "{x:02x}");
        h
    });
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// The one version a rollback can go to: the release before the live one (Halite Deploy rolls
/// back to the previous release, not to any version). Versions come newest first.
#[must_use]
pub fn rollback_target(detail: &ProjectDetail) -> Option<&Version> {
    let current = detail.project.current_version.as_deref()?;
    let at = detail.versions.iter().position(|v| v.version == current)?;
    detail.versions.get(at + 1)
}

/// Ids may come as numbers or strings; the app keeps them as text.
fn id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Text(String),
        Number(u64),
    }
    Ok(match Id::deserialize(d)? {
        Id::Text(s) => s,
        Id::Number(n) => n.to_string(),
    })
}

/// What the dashboard shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dashboard {
    /// The servers.
    pub servers: Vec<Server>,
    /// The projects.
    pub projects: Vec<Project>,
    /// The latest jobs, newest first.
    pub jobs: Vec<Job>,
}

/// Why an API call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// No answer.
    Net(NetError),
    /// The access token was refused (`invalid_token`): renew it and try once more.
    Unauthorized,
    /// A problem document: the status, its `code` and its message.
    Problem {
        /// The HTTP status.
        status: u16,
        /// The problem's `code` (e.g. `insufficient_role`).
        code: String,
        /// What to tell the person.
        detail: String,
    },
    /// An answer the app can't read.
    Malformed(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Net(e) => write!(f, "{e}"),
            Self::Unauthorized => f.write_str("Halite Deploy didn't accept the sign-in."),
            Self::Problem { detail, .. } => f.write_str(detail),
            Self::Malformed(e) => write!(f, "Halite Deploy answered unexpectedly ({e})."),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<NetError> for ApiError {
    fn from(e: NetError) -> Self {
        Self::Net(e)
    }
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    code: Option<String>,
}

/// Halite Deploy's API at `base` (e.g. `https://deploy.halite.sh/api/v1`).
pub struct Api {
    base: String,
    /// Each URL's last `ETag` and body.
    cache: Mutex<HashMap<String, (String, Vec<u8>)>>,
}

impl fmt::Debug for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Api({})", self.base)
    }
}

impl Api {
    /// The API of Halite Deploy at `resource` (its URL, as in the access token's audience).
    #[must_use]
    pub fn new(resource: &str) -> Self {
        Self { base: format!("{}/api/v1", resource.trim_end_matches('/')), cache: Mutex::default() }
    }

    /// GETs `path` (from `/`, under the API's base) as `T`.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn get<T: DeserializeOwned>(
        &self,
        transport: &dyn Transport,
        token: &str,
        path: &str,
    ) -> Result<T, ApiError> {
        let url = format!("{}{path}", self.base);
        let mut request = Request::get(&url);
        request.headers.push(("authorization".into(), format!("Bearer {token}")));
        request.headers.push(("accept".into(), "application/json".into()));
        let cached = self.cache.lock().ok().and_then(|c| c.get(&url).cloned());
        if let Some((etag, _)) = &cached {
            request.headers.push(("if-none-match".into(), etag.clone()));
        }
        let response = transport.send(&request)?;
        let body = match response.status {
            304 => cached
                .map(|(_, body)| body)
                .ok_or_else(|| ApiError::Malformed("304 without a cached copy".into()))?,
            200..=299 => {
                if let (Some(etag), Ok(mut cache)) = (response.header("etag"), self.cache.lock()) {
                    cache.insert(url, (etag.to_owned(), response.body.clone()));
                }
                response.body
            }
            status => return Err(problem(status, &response.body, response.header("www-authenticate"))),
        };
        serde_json::from_slice(&body).map_err(|e| ApiError::Malformed(e.to_string()))
    }

    /// POSTs a JSON `body` to `path` with extra `headers`; the answer as JSON (`null` when
    /// there's no body).
    fn post(
        &self,
        transport: &dyn Transport,
        token: &str,
        path: &str,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
    ) -> Result<serde_json::Value, ApiError> {
        let mut request = Request {
            method: Method::Post,
            url: format!("{}{path}", self.base),
            headers,
            body: Some(("application/json".into(), body)),
        };
        request.headers.push(("authorization".into(), format!("Bearer {token}")));
        request.headers.push(("accept".into(), "application/json".into()));
        let response = transport.send(&request)?;
        if !response.ok() {
            return Err(problem(response.status, &response.body, response.header("www-authenticate")));
        }
        if response.body.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_slice(&response.body).map_err(|e| ApiError::Malformed(e.to_string()))
    }

    /// Registers this phone's device key (base64url SPKI DER, P-256). Needs a fresh
    /// sign-in (within 5 minutes). Returns the key's id.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn register_key(
        &self,
        transport: &dyn Transport,
        token: &str,
        name: &str,
        spki: &[u8],
    ) -> Result<String, ApiError> {
        let body =
            serde_json::json!({"name": name, "public_key": crate::jose::b64url(spki), "attestation": null});
        let answer =
            self.post(transport, token, "/device-keys", body.to_string().into_bytes(), Vec::new())?;
        id_field(&answer, "key_id")
    }

    /// Checks this phone's stored key is still registered: `None` when it was removed
    /// (or isn't this person's). Called after every sign-in, so a removed key is set up again
    /// while the sign-in is fresh, and before any action asks for biometrics.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn device_key(
        &self,
        transport: &dyn Transport,
        token: &str,
        key_id: &str,
    ) -> Result<Option<DeviceKeyInfo>, ApiError> {
        match self.get(transport, token, &format!("/device-keys/{}", crate::form::encode(key_id))) {
            Ok(info) => Ok(Some(info)),
            Err(ApiError::Problem { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// This person's registered device keys, newest first (for "Review phones that can
    /// deploy").
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn device_keys(
        &self,
        transport: &dyn Transport,
        token: &str,
    ) -> Result<Vec<DeviceKeyInfo>, ApiError> {
        self.get(transport, token, "/device-keys")
    }

    /// Removes a device key (signing out on this phone).
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn remove_key(&self, transport: &dyn Transport, token: &str, key_id: &str) -> Result<(), ApiError> {
        let mut request = Request {
            method: Method::Delete,
            url: format!("{}/device-keys/{}", self.base, crate::form::encode(key_id)),
            headers: vec![("authorization".into(), format!("Bearer {token}"))],
            body: None,
        };
        request.headers.push(("accept".into(), "application/json".into()));
        let response = transport.send(&request)?;
        if response.ok() {
            Ok(())
        } else {
            Err(problem(response.status, &response.body, response.header("www-authenticate")))
        }
    }

    /// Gets a nonce and the bytes the device key must sign for `action`.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn prepare(
        &self,
        transport: &dyn Transport,
        token: &str,
        action: Action,
        key_id: &str,
        jti: &str,
    ) -> Result<Prepared, ApiError> {
        let answer = self.post(transport, token, "/nonce", Vec::new(), Vec::new())?;
        let nonce = answer
            .get("nonce")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| ApiError::Malformed("no nonce".into()))?
            .to_owned();
        let (path, body) = action.path_and_body();
        let full_path = format!("{}{path}", self.base_path());
        let input = signing_input("POST", &full_path, &body, &nonce, key_id, jti);
        Ok(Prepared { action, nonce, input, idempotency_key: idempotency_key() })
    }

    /// Prepares `previous` again for a retry (after a timeout, or a `409 in_progress`): a
    /// fresh nonce and so a fresh signature (a new prompt), the same idempotency key, so
    /// Halite Deploy does it once and answers the retry with the first result.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn prepare_again(
        &self,
        transport: &dyn Transport,
        token: &str,
        previous: &Prepared,
        key_id: &str,
        jti: &str,
    ) -> Result<Prepared, ApiError> {
        let mut next = self.prepare(transport, token, previous.action.clone(), key_id, jti)?;
        next.idempotency_key.clone_from(&previous.idempotency_key);
        Ok(next)
    }

    /// A page of jobs, newest first: the first page, or the one after job `before`.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn jobs(
        &self,
        transport: &dyn Transport,
        token: &str,
        before: Option<&str>,
    ) -> Result<JobPage, ApiError> {
        match before {
            Some(id) => self.get(transport, token, &format!("/jobs?before={}", crate::form::encode(id))),
            None => self.get(transport, token, "/jobs"),
        }
    }

    /// Sends a prepared action with the device key's DER signature. Returns the job it
    /// started, if any.
    ///
    /// # Errors
    /// See [`ApiError`] (e.g. `bad_signature`, `nonce_expired`,
    /// `major_confirmation_required`, `conflict`).
    pub fn act(
        &self,
        transport: &dyn Transport,
        token: &str,
        prepared: &Prepared,
        key_id: &str,
        signature: &[u8],
    ) -> Result<Option<String>, ApiError> {
        let (path, body) = prepared.action.path_and_body();
        let headers = vec![
            ("halite-device-key".into(), key_id.to_owned()),
            ("halite-nonce".into(), prepared.nonce.clone()),
            ("halite-signature".into(), crate::jose::b64url(signature)),
            ("idempotency-key".into(), prepared.idempotency_key.clone()),
        ];
        let answer = self.post(transport, token, &path, body, headers)?;
        // Deploy and rollback answer 202 with the new job; abandon answers 200 with the job.
        Ok(match prepared.action {
            Action::Abandon { .. } => None,
            _ => id_field(&answer, "id").or_else(|_| id_field(&answer, "job_id")).ok(),
        })
    }

    /// The path part of the base URL (e.g. `/api/v1`), as the server sees requests.
    fn base_path(&self) -> &str {
        self.base
            .find("://")
            .and_then(|i| self.base[i + 3..].find('/').map(|j| &self.base[i + 3 + j..]))
            .unwrap_or("")
    }

    /// Everything the dashboard shows.
    ///
    /// # Errors
    /// The first call that fails.
    pub fn dashboard(&self, transport: &dyn Transport, token: &str) -> Result<Dashboard, ApiError> {
        Ok(Dashboard {
            servers: self.get(transport, token, "/servers")?,
            projects: self.get(transport, token, "/projects")?,
            jobs: self.get::<JobPage>(transport, token, "/jobs")?.items,
        })
    }

    /// A project's versions and recent jobs.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn project(
        &self,
        transport: &dyn Transport,
        token: &str,
        name: &str,
    ) -> Result<ProjectDetail, ApiError> {
        self.get(transport, token, &format!("/projects/{}", crate::form::encode(name)))
    }

    /// A job.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn job(&self, transport: &dyn Transport, token: &str, id: &str) -> Result<Job, ApiError> {
        self.get(transport, token, &format!("/jobs/{}", crate::form::encode(id)))
    }

    /// A job's log from byte `after` on.
    ///
    /// # Errors
    /// See [`ApiError`].
    pub fn log(
        &self,
        transport: &dyn Transport,
        token: &str,
        id: &str,
        after: u64,
    ) -> Result<LogChunk, ApiError> {
        self.get(transport, token, &format!("/jobs/{}/log?after={after}", crate::form::encode(id)))
    }

    /// Forgets the cached answers (signing out, or another person signing in).
    pub fn clear_cache(&self) {
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
    }
}

/// An id field, number or text.
fn id_field(v: &serde_json::Value, name: &str) -> Result<String, ApiError> {
    match v.get(name) {
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(serde_json::Value::Number(n)) => Ok(n.to_string()),
        _ => Err(ApiError::Malformed(format!("no {name}"))),
    }
}

fn problem(status: u16, body: &[u8], challenge: Option<&str>) -> ApiError {
    let parsed: Option<Problem> = serde_json::from_slice(body).ok();
    let code = parsed.as_ref().and_then(|p| p.code.clone()).unwrap_or_default();
    if status == 401 && (code == "invalid_token" || challenge.is_some_and(|c| c.contains("invalid_token"))) {
        return ApiError::Unauthorized;
    }
    let detail = parsed
        .and_then(|p| p.detail.or_else(|| (!p.title.is_empty()).then_some(p.title)))
        .unwrap_or_else(|| format!("Halite Deploy answered with status {status}."));
    ApiError::Problem { status, code, detail }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{self, FakeSuite};
    use crate::oidc::{Provider, begin, finish};

    fn token(suite: &FakeSuite) -> String {
        let config = fake::config();
        let provider = Provider::discover(suite, &config).unwrap();
        let (url, pending) = begin(&provider, &config, suite.now()).unwrap();
        let callback = suite.authorize(&url).unwrap();
        finish(suite, &provider, &config, &pending, &callback, suite.now()).unwrap().access_token.to_string()
    }

    #[test]
    fn reads_the_dashboard_and_polls_cheaply() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let token = token(&suite);
        let first = api.dashboard(&suite, &token).unwrap();
        assert!(!first.servers.is_empty() && !first.projects.is_empty() && !first.jobs.is_empty());
        let bodies = suite.api_bodies_sent();
        assert_eq!(api.dashboard(&suite, &token).unwrap(), first);
        assert_eq!(suite.api_bodies_sent(), bodies, "unchanged lists come back as 304s");

        suite.set_server_online("hetzner-vc", false);
        let next = api.dashboard(&suite, &token).unwrap();
        assert!(!next.servers.iter().find(|s| s.name == "hetzner-vc").unwrap().online);
        assert_eq!(suite.api_bodies_sent(), bodies + 1, "only the changed list is sent again");
    }

    #[test]
    fn a_refused_token_is_unauthorized() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        assert_eq!(api.dashboard(&suite, "not-a-token"), Err(ApiError::Unauthorized));
        let token = token(&suite);
        suite.advance(fake::ACCESS_LIFETIME + 1);
        assert_eq!(api.dashboard(&suite, &token), Err(ApiError::Unauthorized), "expired");
    }

    #[test]
    fn problems_carry_their_code_and_message() {
        let body = br#"{"type":"about:blank","title":"Forbidden","status":403,"detail":"You can't deploy this project.","code":"insufficient_role"}"#;
        assert_eq!(
            problem(403, body, None),
            ApiError::Problem {
                status: 403,
                code: "insufficient_role".into(),
                detail: "You can't deploy this project.".into()
            }
        );
        assert_eq!(
            problem(502, b"<html>", None),
            ApiError::Problem {
                status: 502,
                code: String::new(),
                detail: "Halite Deploy answered with status 502.".into()
            }
        );
        assert_eq!(problem(401, b"", Some(r#"Bearer error="invalid_token""#)), ApiError::Unauthorized);
    }

    #[test]
    fn reads_a_project_a_job_and_its_log_in_pieces() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let token = token(&suite);
        let p = api.project(&suite, &token, "vclubroom").unwrap();
        assert_eq!(p.project.current_version.as_deref(), Some("v1.4.2"));
        assert_eq!(rollback_target(&p).map(|v| v.version.as_str()), Some("v1.4.1"));
        assert!(p.versions.iter().any(|v| v.major_from_current), "{:?}", p.versions);
        assert!(p.history.iter().all(|j| j.project == "vclubroom"));
        assert!(matches!(api.project(&suite, &token, "nope"), Err(ApiError::Problem { status: 404, .. })));

        let job = api.job(&suite, &token, "43").unwrap();
        assert_eq!(job.state, "running");
        let first = api.log(&suite, &token, "43", 0).unwrap();
        assert!(!first.done && !first.text.is_empty());
        suite.finish_job("43", "succeeded", "done\n");
        let rest = api.log(&suite, &token, "43", first.offset).unwrap();
        assert!(rest.done);
        assert_eq!(rest.text, "done\n", "only what came after");
        assert_eq!(api.job(&suite, &token, "43").unwrap().state, "succeeded");
    }

    /// A fresh sign-in's token, and the phone's key registered with it.
    fn with_key(suite: &FakeSuite, api: &Api) -> (String, crate::fake::DeviceKey, String) {
        let token = token(suite);
        let key = crate::fake::DeviceKey::new();
        let key_id = api.register_key(suite, &token, "Test phone", &key.spki()).unwrap();
        (token, key, key_id)
    }

    fn jti(token: &str) -> String {
        crate::jose::claims_unverified(token).unwrap()["jti"].as_str().unwrap().to_owned()
    }

    fn deploy(version: &str, confirm_major: bool) -> Action {
        Action::Deploy { project: "vclubroom".into(), version: version.into(), confirm_major }
    }

    /// A password change signs the phone out, but its device key stays registered: after
    /// signing in again, the stored key id signs actions with no new registration.
    #[test]
    fn the_device_key_outlives_a_password_change() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let (_, key, key_id) = with_key(&suite, &api);
        suite.revoke_everything_because("password_changed");
        let token = token(&suite);
        let prepared = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        let signature = key.sign(&prepared.input);
        assert!(api.act(&suite, &token, &prepared, &key_id, &signature).unwrap().is_some());
        assert_eq!(suite.device_key_count(), 1);
    }

    #[test]
    fn the_phone_checks_its_key_is_still_registered() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let (token, key, key_id) = with_key(&suite, &api);
        let info = api.device_key(&suite, &token, &key_id).unwrap().expect("registered");
        assert_eq!(
            (info.key_id.as_str(), info.name.as_str(), info.last_used_at),
            (key_id.as_str(), "Test phone", None)
        );

        let prepared = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        api.act(&suite, &token, &prepared, &key_id, &key.sign(&prepared.input)).unwrap();
        assert!(api.device_key(&suite, &token, &key_id).unwrap().unwrap().last_used_at.is_some());

        let second =
            api.register_key(&suite, &token, "Tablet", &crate::fake::DeviceKey::new().spki()).unwrap();
        let all = api.device_keys(&suite, &token).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|k| k.key_id == second) && all.iter().any(|k| k.key_id == key_id));
        assert!(all[0].created_at >= all[1].created_at, "newest first");

        // Removed on the web: the phone learns it before asking for biometrics.
        suite.remove_device_key(&key_id);
        assert_eq!(api.device_key(&suite, &token, &key_id).unwrap(), None);
        assert_eq!(api.device_key(&suite, &token, "dk_unknown").unwrap(), None);
    }

    #[test]
    fn a_signed_deploy_starts_a_job_once() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let (token, key, key_id) = with_key(&suite, &api);
        let prepared = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        let signature = key.sign(&prepared.input);
        let job = api.act(&suite, &token, &prepared, &key_id, &signature).unwrap().expect("a job");
        assert_eq!(api.job(&suite, &token, &job).unwrap().state, "running");
        // The same request sent again as is: its nonce is used up (a retry needs a fresh one,
        // see a_retry_with_the_same_key_gets_the_first_answer).
        assert!(matches!(
            api.act(&suite, &token, &prepared, &key_id, &signature),
            Err(ApiError::Problem { ref code, .. }) if code == "nonce_expired"
        ));
    }

    #[test]
    fn a_wrong_or_missing_signature_is_refused() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let (token, key, key_id) = with_key(&suite, &api);
        let code = |r: Result<Option<String>, ApiError>| match r {
            Err(ApiError::Problem { code, .. }) => code,
            other => panic!("{other:?}"),
        };

        // Signed by another key.
        let p = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        let stranger = crate::fake::DeviceKey::new();
        assert_eq!(code(api.act(&suite, &token, &p, &key_id, &stranger.sign(&p.input))), "bad_signature");

        // A signature for a different action can't be reused.
        let p = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        let mut other = p.clone();
        other.action =
            Action::Rollback { project: "vclubroom".into(), version: "1.4.1".into(), confirm_major: false };
        assert_eq!(code(api.act(&suite, &token, &other, &key_id, &key.sign(&p.input))), "bad_signature");

        // A nonce works once.
        let p = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        let sig = key.sign(&p.input);
        api.act(&suite, &token, &p, &key_id, &sig).unwrap();
        let mut again = p.clone();
        again.idempotency_key = idempotency_key();
        assert_eq!(code(api.act(&suite, &token, &again, &key_id, &sig)), "nonce_expired");

        assert_eq!(code(api.act(&suite, &token, &p, "dk_unknown", &sig)), "unknown_device_key");
    }

    #[test]
    fn a_major_change_needs_confirming_and_one_job_runs_at_a_time() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let (token, key, key_id) = with_key(&suite, &api);
        let run = |action: Action| {
            let p = api.prepare(&suite, &token, action, &key_id, &jti(&token)).unwrap();
            api.act(&suite, &token, &p, &key_id, &key.sign(&p.input))
        };
        let code = |r: Result<Option<String>, ApiError>| match r {
            Err(ApiError::Problem { code, .. }) => code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(run(deploy("v2.0.0", false))), "major_confirmation_required");
        let job = run(deploy("v2.0.0", true)).unwrap().unwrap();
        assert_eq!(code(run(deploy("v1.4.2", false))), "conflict", "a job is running");

        // Abandon: only an admin, only a lost job.
        assert_eq!(code(run(Action::Abandon { job: job.clone() })), "insufficient_role");
        let rollback = |version: &str| Action::Rollback {
            project: "vclubroom".into(),
            version: version.into(),
            confirm_major: false,
        };
        suite.finish_job(&job, "succeeded", "");
        assert_eq!(
            code(run(rollback("v1.4.1"))),
            "rollback_target_changed",
            "the live version is v2.0.0 now"
        );
        assert!(run(rollback("v1.4.2")).unwrap().is_some());
    }

    #[test]
    fn an_admin_abandons_a_lost_job() {
        let suite = FakeSuite::new();
        suite.set_roles(&["admin"]);
        let api = Api::new(&fake::config().resource);
        let (token, key, key_id) = with_key(&suite, &api);
        let run = |action: Action| {
            let p = api.prepare(&suite, &token, action, &key_id, &jti(&token)).unwrap();
            api.act(&suite, &token, &p, &key_id, &key.sign(&p.input))
        };
        assert!(
            matches!(run(Action::Abandon { job: "43".into() }), Err(ApiError::Problem { ref code, .. }) if code == "conflict"),
            "running, not lost"
        );
        suite.lose_job("43");
        let job = api.job(&suite, &token, "43").unwrap();
        assert!(job.can_abandon(true) && !job.can_abandon(false));
        assert_eq!(run(Action::Abandon { job: "43".into() }).unwrap(), None);
        assert_eq!(api.job(&suite, &token, "43").unwrap().phase(), JobPhase::Failed);
    }

    #[test]
    fn a_retry_with_the_same_key_gets_the_first_answer() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let (token, key, key_id) = with_key(&suite, &api);
        let first = api.prepare(&suite, &token, deploy("v1.4.1", false), &key_id, &jti(&token)).unwrap();
        let job = api.act(&suite, &token, &first, &key_id, &key.sign(&first.input)).unwrap();
        let again = api.prepare_again(&suite, &token, &first, &key_id, &jti(&token)).unwrap();
        assert_ne!(again.nonce, first.nonce);
        assert_eq!(
            api.act(&suite, &token, &again, &key_id, &key.sign(&again.input)).unwrap(),
            job,
            "the first answer"
        );

        // The same key for a different request is refused.
        let mut other = api.prepare(&suite, &token, deploy("v1.4.2", false), &key_id, &jti(&token)).unwrap();
        other.idempotency_key.clone_from(&first.idempotency_key);
        assert!(matches!(
            api.act(&suite, &token, &other, &key_id, &key.sign(&other.input)),
            Err(ApiError::Problem { status: 422, ref code, .. }) if code == "idempotency_key_reused"
        ));
    }

    #[test]
    fn adding_a_key_needs_a_fresh_sign_in() {
        let suite = FakeSuite::new();
        let api = Api::new(&fake::config().resource);
        let old = token(&suite);
        suite.advance(301);
        let key = crate::fake::DeviceKey::new();
        assert!(matches!(
            api.register_key(&suite, &old, "Phone", &key.spki()),
            Err(ApiError::Problem { ref code, .. }) if code == "reauthentication_required"
        ));
        assert!(matches!(
            api.register_key(&suite, &token(&suite), "Phone", &[1, 2, 3]),
            Err(ApiError::Problem { status: 400, .. })
        ));
    }

    #[test]
    fn the_signing_input_is_the_agreed_lines() {
        let input = signing_input("POST", "/api/v1/jobs/7/abandon", b"", "n1", "dk_1", "j1");
        assert_eq!(
            String::from_utf8(input).unwrap(),
            "halite-signed-request-v1\nPOST\n/api/v1/jobs/7/abandon\n47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU\nn1\ndk_1\nj1"
        );
        let k = idempotency_key();
        assert_eq!(k.len(), 36);
        assert_eq!(&k[14..15], "4");
    }

    #[test]
    fn ids_may_be_numbers_or_text() {
        let job: Job = serde_json::from_str(
            r#"{"id":7,"project":"p","kind":"deploy","version":"1.0.0","state":"running","by":"me","started_at":1}"#,
        )
        .unwrap();
        assert_eq!(job.id, "7");
        assert_eq!(job.finished_at, None);
    }
}
