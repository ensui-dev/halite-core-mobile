//! Signing in to the suite through Halite ID, off the event loop: discovery and the code
//! exchange run on worker threads, and the browser step goes through the platform (an App
//! Link on Android; the in-memory Halite ID on the desktop).

use std::fmt;
use std::sync::{Arc, Mutex};

use halite_app_core::unix_now;
use halite_app_net::api::{Action, Job};
use halite_app_net::oidc;
use halite_app_net::{
    Api, ApiError, Config, Dashboard, LogChunk, OidcError, ProjectDetail, Provider, Session, Transport,
};
use halite_app_platform::{AuthError, Platform, Prompt};
use zeroize::Zeroizing;

/// Why signing in ended without a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInError {
    /// The person cancelled.
    Cancelled,
    /// The browser couldn't be opened (the platform's message).
    Browser(String),
    /// Halite ID or the network; see [`OidcError`].
    Oidc(OidcError),
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Cancelled."),
            Self::Browser(e) => write!(f, "The browser couldn't open: {e}"),
            Self::Oidc(e) => write!(f, "{e}"),
        }
    }
}

/// Why the dashboard couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The sign-in is over: sign in again.
    SignedOut,
    /// Renewing the access token failed for another reason (e.g. offline).
    Oidc(OidcError),
    /// Halite CI/CD's API.
    Api(ApiError),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignedOut => f.write_str("You've been signed out. Sign in again in Settings."),
            Self::Oidc(e) => write!(f, "{e}"),
            Self::Api(e) => write!(f, "{e}"),
        }
    }
}

/// What to read from Halite CI/CD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Want {
    /// Servers, projects and the latest jobs (the Suite page).
    Dashboard,
    /// A project's versions and history.
    Project(String),
    /// A job, and its log from byte `after` on.
    Job {
        /// The job.
        id: String,
        /// The log's bytes already shown.
        after: u64,
    },
}

/// What was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    /// The Suite page's lists.
    Dashboard(Dashboard),
    /// A project.
    Project(ProjectDetail),
    /// A job and the next piece of its log.
    Job(Job, LogChunk),
}

/// A read: what was asked, the renewed sign-in to keep (if the token was renewed), and
/// what came back or why not.
#[derive(Debug)]
pub struct Fetched {
    /// What was asked for.
    pub want: Want,
    /// Keep this instead of the old sign-in (Halite ID rotated the refresh token).
    pub renewed: Option<Session>,
    /// What was read, or why not.
    pub result: Result<View, FetchError>,
}

/// Why a deploy, rollback or abandon didn't happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActError {
    /// The person cancelled the prompt.
    Cancelled,
    /// This phone has no registered device key (or it was invalidated): sign in again.
    NoDeviceKey,
    /// The prompt failed (the platform's message).
    Prompt(String),
    /// Halite ID or Halite CI/CD refused, or no answer.
    Fetch(FetchError),
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Cancelled."),
            Self::NoDeviceKey => {
                f.write_str("This phone can't confirm deploys yet. Sign out and in again in Settings.")
            }
            Self::Prompt(e) => write!(f, "Confirming failed: {e}"),
            Self::Fetch(e) => write!(f, "{e}"),
        }
    }
}

/// A deploy, rollback or abandon ended: the renewed sign-in to keep, and the job started.
#[derive(Debug)]
pub struct Acted {
    /// Keep this instead of the old sign-in.
    pub renewed: Option<Session>,
    /// The job started (none for an abandon), or why not.
    pub result: Result<Option<String>, ActError>,
}

fn fetch_error(e: ApiError) -> FetchError {
    if e == ApiError::Unauthorized { FetchError::SignedOut } else { FetchError::Api(e) }
}

/// The suite: where Halite ID and Halite CI/CD are and how to reach them.
pub struct Suite {
    transport: Arc<dyn Transport>,
    config: Config,
    api: Api,
    /// Halite ID's endpoints and keys, read once.
    provider: Mutex<Option<Provider>>,
}

impl Suite {
    /// The suite at `config`, reached through `transport`.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>, config: Config) -> Arc<Self> {
        let api = Api::new(&config.resource);
        Arc::new(Self { transport, config, api, provider: Mutex::new(None) })
    }

    /// The owner's suite, over HTTPS.
    #[must_use]
    pub fn real() -> Arc<Self> {
        Self::new(Arc::new(halite_app_net::Https::new()), Config::suite())
    }

    fn provider(&self) -> Result<Provider, OidcError> {
        if let Some(p) = self.provider.lock().ok().and_then(|p| p.clone()) {
            return Ok(p);
        }
        let p = Provider::discover(self.transport.as_ref(), &self.config)?;
        if let Ok(mut cached) = self.provider.lock() {
            *cached = Some(p.clone());
        }
        Ok(p)
    }

    /// Signs in: Halite ID's page opens in the browser, and `done` gets the session (or why
    /// not) once the browser comes back, on a worker thread.
    pub fn sign_in(
        self: &Arc<Self>,
        platform: &Arc<Platform>,
        done: impl FnOnce(Result<Session, SignInError>) + Send + 'static,
    ) {
        let (suite, platform) = (self.clone(), platform.clone());
        std::thread::spawn(move || {
            let started = suite
                .provider()
                .and_then(|provider| Ok((oidc::begin(&provider, &suite.config, unix_now())?, provider)));
            let ((url, pending), provider) = match started {
                Ok(s) => s,
                Err(e) => return done(Err(SignInError::Oidc(e))),
            };
            let state = pending.state().to_owned();
            let keys = platform.clone();
            platform.sign_in(
                &url,
                &state,
                Box::new(move |answer| {
                    let callback = match answer {
                        Ok(bytes) => Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()),
                        Err(AuthError::Cancelled) => return done(Err(SignInError::Cancelled)),
                        Err(e) => return done(Err(SignInError::Browser(e.to_string()))),
                    };
                    // The platform calls back on its UI thread: the exchange goes elsewhere.
                    std::thread::spawn(move || {
                        let session = oidc::finish(
                            suite.transport.as_ref(),
                            &provider,
                            &suite.config,
                            &pending,
                            &callback,
                            unix_now(),
                        );
                        done(session.map(|s| suite.add_device_key(&keys, s)).map_err(SignInError::Oidc));
                    });
                }),
            );
        });
    }

    /// Reads `want` on a worker thread, renewing the access token first when it's about to
    /// expire, and once more if Halite CI/CD refuses it. `done` gets the result.
    pub fn read(self: &Arc<Self>, session: Session, want: Want, done: impl FnOnce(Fetched) + Send + 'static) {
        let suite = self.clone();
        std::thread::spawn(move || done(suite.fetch(session, want)));
    }

    fn call(&self, token: &str, want: &Want) -> Result<View, ApiError> {
        let t = self.transport.as_ref();
        Ok(match want {
            Want::Dashboard => View::Dashboard(self.api.dashboard(t, token)?),
            Want::Project(name) => View::Project(self.api.project(t, token, name)?),
            Want::Job { id, after } => {
                View::Job(self.api.job(t, token, id)?, self.api.log(t, token, id, *after)?)
            }
        })
    }

    fn renew(&self, session: &Session) -> Result<Session, FetchError> {
        let provider = self.provider().map_err(FetchError::Oidc)?;
        oidc::refresh(self.transport.as_ref(), &provider, &self.config, session, unix_now()).map_err(|e| {
            match e {
                OidcError::SignedOut => FetchError::SignedOut,
                e => FetchError::Oidc(e),
            }
        })
    }

    fn fetch(&self, session: Session, want: Want) -> Fetched {
        let mut renewed = None;
        let mut current = session;
        if current.needs_refresh(unix_now()) {
            match self.renew(&current) {
                Ok(next) => {
                    current = next.clone();
                    renewed = Some(next);
                }
                Err(e) => return Fetched { want, renewed, result: Err(e) },
            }
        }
        let mut result = self.call(&current.access_token, &want);
        if result == Err(ApiError::Unauthorized) && renewed.is_none() {
            match self.renew(&current) {
                Ok(next) => {
                    result = self.call(&next.access_token, &want);
                    renewed = Some(next);
                }
                Err(e) => return Fetched { want, renewed, result: Err(e) },
            }
        }
        let result = result.map_err(|e| {
            if e == ApiError::Unauthorized { FetchError::SignedOut } else { FetchError::Api(e) }
        });
        Fetched { want, renewed, result }
    }

    /// Forgets cached answers (after signing out).
    pub fn forget(&self) {
        self.api.clear_cache();
    }

    /// Registers this phone's device key (making one if needed) with Halite CI/CD, which
    /// needs the fresh sign-in. Without it the person can look but not deploy; the session
    /// is kept either way.
    fn add_device_key(&self, platform: &Platform, mut session: Session) -> Session {
        let spki = match platform.device_key() {
            Ok(Some(k)) => Ok(k),
            Ok(None) => platform.create_device_key(),
            Err(e) => Err(e),
        };
        let registered = spki.map_err(|e| e.to_string()).and_then(|k| {
            self.api
                .register_key(self.transport.as_ref(), &session.access_token, "Halite app", &k)
                .map_err(|e| e.to_string())
        });
        match registered {
            Ok(id) => session.device_key_id = Some(id),
            Err(e) => eprintln!("this phone's key couldn't be registered: {e}"),
        }
        session
    }

    /// Deploys, rolls back or abandons: a nonce from Halite CI/CD, the device key's
    /// signature behind the system prompt, then the request. `done` gets the job started
    /// (if any) on a worker thread.
    pub fn act(
        self: &Arc<Self>,
        platform: &Arc<Platform>,
        session: Session,
        action: Action,
        prompt_title: String,
        done: impl FnOnce(Acted) + Send + 'static,
    ) {
        let (suite, platform) = (self.clone(), platform.clone());
        std::thread::spawn(move || {
            let Some(key_id) = session.device_key_id.clone() else {
                return done(Acted { renewed: None, result: Err(ActError::NoDeviceKey) });
            };
            let mut renewed = None;
            let mut current = session;
            if current.needs_refresh(unix_now()) {
                match suite.renew(&current) {
                    Ok(next) => {
                        current = next.clone();
                        renewed = Some(next);
                    }
                    Err(e) => return done(Acted { renewed, result: Err(ActError::Fetch(e)) }),
                }
            }
            let jti = current.access_jti().unwrap_or_default();
            let prepared = match suite.api.prepare(
                suite.transport.as_ref(),
                &current.access_token,
                action,
                &key_id,
                &jti,
            ) {
                Ok(p) => p,
                Err(e) => return done(Acted { renewed, result: Err(ActError::Fetch(fetch_error(e))) }),
            };
            let input = prepared.input.clone();
            platform.sign_with_device_key(
                &input,
                Prompt { title: &prompt_title, subtitle: "Confirm it's you" },
                Box::new(move |signed| {
                    let signature = match signed {
                        Ok(s) => s,
                        Err(AuthError::Cancelled) => {
                            return done(Acted { renewed, result: Err(ActError::Cancelled) });
                        }
                        Err(AuthError::KeyInvalidated | AuthError::NoKey) => {
                            return done(Acted { renewed, result: Err(ActError::NoDeviceKey) });
                        }
                        Err(e) => {
                            return done(Acted { renewed, result: Err(ActError::Prompt(e.to_string())) });
                        }
                    };
                    std::thread::spawn(move || {
                        let result = suite
                            .api
                            .act(
                                suite.transport.as_ref(),
                                &current.access_token,
                                &prepared,
                                &key_id,
                                &signature,
                            )
                            .map_err(|e| ActError::Fetch(fetch_error(e)));
                        done(Acted { renewed, result });
                    });
                }),
            );
        });
    }

    /// Signs out at Halite ID in the background (best effort: the app has already
    /// forgotten the tokens).
    pub fn sign_out(self: &Arc<Self>, session: Session) {
        let suite = self.clone();
        std::thread::spawn(move || {
            // This phone's key first: CI/CD stops accepting its signatures.
            if let Some(key_id) = &session.device_key_id
                && let Err(e) = suite.api.remove_key(suite.transport.as_ref(), &session.access_token, key_id)
            {
                eprintln!("removing this phone's key at Halite CI/CD failed: {e}");
            }
            if let Ok(provider) = suite.provider()
                && let Err(e) = oidc::revoke(suite.transport.as_ref(), &provider, &suite.config, &session)
            {
                eprintln!("signing out at Halite ID failed: {e}");
            }
        });
    }
}
