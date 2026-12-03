//! The Halite app's network side: HTTPS requests ([`http`]), checking Halite ID's signed
//! tokens ([`jose`]), signing in through Halite ID ([`oidc`]) and Halite Deploy's API
//! ([`api`]). No UI and no platform
//! APIs, so it's all tested on the desktop, against the in-memory Halite ID in [`fake`].

pub mod api;
pub mod form;
pub mod http;
pub mod jose;
pub mod oidc;

#[cfg(feature = "fake")]
pub mod fake;

pub use api::{Api, ApiError, Dashboard, DeviceKeyInfo, LogChunk, ProjectDetail};
pub use http::{Https, NetError, Request, Response, Transport};
pub use oidc::{Config, OidcError, Pending, Provider, Session, SignOutReason};
