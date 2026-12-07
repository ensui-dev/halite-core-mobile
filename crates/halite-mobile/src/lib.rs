//! The Halite mobile suite's core, shared by the native apps (through halite-mobile-ffi): accounts, `otpauth://`
//! import, QR codes, codes and the encrypted vault. No UI, no platform APIs, so it's tested on the desktop.

pub mod accounts;
pub mod backup;
pub mod otpauth;
pub mod qr;
pub mod session;
pub mod vault;
#[cfg(test)]
mod vectors;
pub mod website;

pub use accounts::{Account, Accounts, AddError, Code, EditError, Merged, unix_now};
pub use backup::BackupError;
pub use otpauth::{OtpAuth, ParseError};
pub use session::{BackupNeed, OpenVault, SessionError};
pub use vault::{DataKey, VaultError};
pub use website::InvalidWebsite;
