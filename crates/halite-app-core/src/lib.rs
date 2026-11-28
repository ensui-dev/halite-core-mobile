//! The Halite app's platform-independent core, shared by every UI: accounts, `otpauth://`
//! import and codes. No UI, no platform APIs, so it's tested on the desktop.

pub mod accounts;
pub mod otpauth;

pub use accounts::{Account, Accounts, AddError, Code, unix_now};
pub use otpauth::{OtpAuth, ParseError};
