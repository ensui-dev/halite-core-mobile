//! Halite CI/CD's JSON API (`/api/v1`), as agreed for M2 (suite decisions D39–D42): servers,
//! projects and jobs, with a Bearer access token from Halite ID. GETs carry the last
//! `ETag`, so polling an unchanged list costs a `304` and no body. Errors are RFC 9457
//! problem documents with a `code` the app acts on.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};

use crate::http::{NetError, Request, Transport};

/// A server running the CI/CD agent.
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
    /// `sent`, `running`, `succeeded`, `failed`, `lost` or `abandoned`.
    pub state: String,
    /// Who started it.
    pub by: String,
    /// When it started (unix seconds).
    pub started_at: u64,
    /// When it ended.
    #[serde(default)]
    pub finished_at: Option<u64>,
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
            Self::Unauthorized => f.write_str("Halite CI/CD didn't accept the sign-in."),
            Self::Problem { detail, .. } => f.write_str(detail),
            Self::Malformed(e) => write!(f, "Halite CI/CD answered unexpectedly ({e})."),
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

/// Halite CI/CD's API at `base` (e.g. `https://halite-cicd.ensui.dev/api/v1`).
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
    /// The API of the CI/CD at `resource` (its URL, as in the access token's audience).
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

fn problem(status: u16, body: &[u8], challenge: Option<&str>) -> ApiError {
    let parsed: Option<Problem> = serde_json::from_slice(body).ok();
    let code = parsed.as_ref().and_then(|p| p.code.clone()).unwrap_or_default();
    if status == 401 && (code == "invalid_token" || challenge.is_some_and(|c| c.contains("invalid_token"))) {
        return ApiError::Unauthorized;
    }
    let detail = parsed
        .and_then(|p| p.detail.or_else(|| (!p.title.is_empty()).then_some(p.title)))
        .unwrap_or_else(|| format!("Halite CI/CD answered with status {status}."));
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
                detail: "Halite CI/CD answered with status 502.".into()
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
        assert_eq!(p.project.current_version.as_deref(), Some("1.4.2"));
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
