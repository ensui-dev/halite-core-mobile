//! Signing in to the suite through Halite ID, off the event loop: discovery and the code
//! exchange run on worker threads, and the browser step goes through the platform (an App
//! Link on Android; the in-memory Halite ID on the desktop).

use std::fmt;
use std::sync::{Arc, Mutex};

use halite_app_core::unix_now;
use halite_app_net::oidc;
use halite_app_net::{Api, ApiError, Config, Dashboard, OidcError, Provider, Session, Transport};
use halite_app_platform::{AuthError, Platform};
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

/// A dashboard read: the renewed sign-in to keep (if the token was renewed), and the
/// dashboard or why not.
#[derive(Debug)]
pub struct Fetched {
    /// Keep this instead of the old sign-in (Halite ID rotated the refresh token).
    pub renewed: Option<Session>,
    /// The dashboard, or why not.
    pub result: Result<Dashboard, FetchError>,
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
                        done(session.map_err(SignInError::Oidc));
                    });
                }),
            );
        });
    }

    /// Reads the dashboard on a worker thread, renewing the access token first when it's
    /// about to expire, and once more if Halite CI/CD refuses it. `done` gets the result.
    pub fn dashboard(self: &Arc<Self>, session: Session, done: impl FnOnce(Fetched) + Send + 'static) {
        let suite = self.clone();
        std::thread::spawn(move || done(suite.fetch(session)));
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

    fn fetch(&self, session: Session) -> Fetched {
        let mut renewed = None;
        let mut current = session;
        if current.needs_refresh(unix_now()) {
            match self.renew(&current) {
                Ok(next) => {
                    current = next.clone();
                    renewed = Some(next);
                }
                Err(e) => return Fetched { renewed, result: Err(e) },
            }
        }
        let mut result = self.api.dashboard(self.transport.as_ref(), &current.access_token);
        if result == Err(ApiError::Unauthorized) && renewed.is_none() {
            match self.renew(&current) {
                Ok(next) => {
                    result = self.api.dashboard(self.transport.as_ref(), &next.access_token);
                    renewed = Some(next);
                }
                Err(e) => return Fetched { renewed, result: Err(e) },
            }
        }
        let result = result.map_err(|e| {
            if e == ApiError::Unauthorized { FetchError::SignedOut } else { FetchError::Api(e) }
        });
        Fetched { renewed, result }
    }

    /// Forgets cached answers (after signing out).
    pub fn forget(&self) {
        self.api.clear_cache();
    }

    /// Signs out at Halite ID in the background (best effort: the app has already
    /// forgotten the tokens).
    pub fn sign_out(self: &Arc<Self>, session: Session) {
        let suite = self.clone();
        std::thread::spawn(move || {
            if let Ok(provider) = suite.provider()
                && let Err(e) = oidc::revoke(suite.transport.as_ref(), &provider, &suite.config, &session)
            {
                eprintln!("signing out at Halite ID failed: {e}");
            }
        });
    }
}
