//! Signing in to the suite through Halite ID, off the event loop: discovery and the code
//! exchange run on worker threads, and the browser step goes through the platform (an App
//! Link on Android; the in-memory Halite ID on the desktop).

use std::fmt;
use std::sync::{Arc, Mutex};

use halite_app_core::unix_now;
use halite_app_net::oidc;
use halite_app_net::{Config, OidcError, Provider, Session, Transport};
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

/// The suite's sign-in: where Halite ID is and how to reach it.
pub struct Suite {
    transport: Arc<dyn Transport>,
    config: Config,
    /// Halite ID's endpoints and keys, read once.
    provider: Mutex<Option<Provider>>,
}

impl Suite {
    /// The suite at `config`, reached through `transport`.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>, config: Config) -> Arc<Self> {
        Arc::new(Self { transport, config, provider: Mutex::new(None) })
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
            platform.sign_in(
                &url,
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
