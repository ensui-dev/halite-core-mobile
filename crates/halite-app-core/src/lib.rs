//! The Halite app's platform-independent core, shared by every UI: accounts, `otpauth://`
//! import, QR codes, codes and the encrypted vault. No UI, no platform APIs, so it's tested on the desktop.

pub mod accounts;
pub mod backup;
pub mod otpauth;
pub mod qr;
pub mod vault;

pub use accounts::{Account, Accounts, AddError, Code, EditError, unix_now};
pub use backup::BackupError;
pub use otpauth::{OtpAuth, ParseError};
pub use vault::{DataKey, VaultError};
