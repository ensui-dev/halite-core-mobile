//! The Halite app's network side: HTTPS requests ([`http`]), checking Halite ID's signed
//! tokens ([`jose`]) and signing in through Halite ID ([`oidc`]). No UI and no platform
//! APIs, so it's all tested on the desktop, against the in-memory Halite ID in [`fake`].

pub mod form;
pub mod http;
pub mod jose;
pub mod oidc;

#[cfg(feature = "fake")]
pub mod fake;

pub use http::{Https, NetError, Request, Response, Transport};
pub use oidc::{Config, OidcError, Pending, Provider, Session};
