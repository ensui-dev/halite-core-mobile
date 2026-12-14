//! The Halite mobile core for Kotlin and Swift (UniFFI). The native apps run the system
//! prompt and the Keystore / Keychain; this is everything else about the vault.
//!
//! **Unlocking.** The native side unwraps the vault's data key behind the prompt and passes
//! it to [`VaultStore::open`]. The bytes are moved into wiped-on-drop memory at once; the
//! native side wipes its own copy right after the call. [`Vault::lock`] (or dropping the
//! object) wipes the key and the accounts here.
//!
//! **Threads.** Every call is synchronous. [`Vault::backup`] and [`open_backup`] run
//! Argon2id (about a second): call them off the UI thread.

#![allow(unsafe_code)]
// Only in UniFFI's generated entry points; none written here.
// UniFFI's exported functions take owned values (the bindings hand over copies).
#![allow(clippy::needless_pass_by_value)]

use std::sync::{Arc, Mutex, MutexGuard};

use halite_mobile::qr::{self, Frame};
use halite_mobile::vault::{DataKey, Store};
use halite_mobile::{Accounts, OpenVault, SessionError, VaultError};
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

/// Why a call failed. Each case carries a message ready to show; in Kotlin and Swift each
/// case is its own exception type whose message is that text (UniFFI's flat errors).
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    /// The data key doesn't open this vault, or the file was altered.
    #[error("{message}")]
    WrongKeyOrDamaged {
        /// What to show.
        message: String,
    },
    /// There's no vault here yet.
    #[error("{message}")]
    NoVault {
        /// What to show.
        message: String,
    },
    /// The setup link was refused (not a link, a duplicate, …).
    #[error("{message}")]
    InvalidLink {
        /// What to show.
        message: String,
    },
    /// The edit was refused.
    #[error("{message}")]
    InvalidEdit {
        /// What to show.
        message: String,
    },
    /// The passphrase doesn't open this backup, or it's damaged.
    #[error("{message}")]
    WrongPassphrase {
        /// What to show.
        message: String,
    },
    /// The backup couldn't be made or read (e.g. the passphrase is too short).
    #[error("{message}")]
    Backup {
        /// What to show.
        message: String,
    },
    /// The vault was locked; unlock again.
    #[error("{message}")]
    Locked {
        /// What to show.
        message: String,
    },
    /// Reading or writing the vault's files failed. The apps show their own sentence for this
    /// (vault.md); `detail` is the system's text, for the local debug log only, never the screen.
    #[error("{message}")]
    Io {
        /// The core's fallback sentence, with no system text.
        message: String,
        /// The system's error, for the local debug log only.
        detail: String,
    },
    /// Something else in the vault failed (contents damaged, a newer format, the random source).
    #[error("{message}")]
    Storage {
        /// What to show.
        message: String,
    },
}

impl From<SessionError> for CoreError {
    fn from(e: SessionError) -> Self {
        let message = e.to_string();
        match e {
            SessionError::Vault(VaultError::Damaged | VaultError::NotAVault) => {
                Self::WrongKeyOrDamaged { message }
            }
            SessionError::NoVault => Self::NoVault { message },
            SessionError::Add(_) => Self::InvalidLink { message },
            SessionError::Edit(_) => Self::InvalidEdit { message },
            SessionError::Backup(halite_mobile::BackupError::WrongPassphraseOrDamaged) => {
                Self::WrongPassphrase { message }
            }
            SessionError::Backup(_) => Self::Backup { message },
            SessionError::Vault(VaultError::Io(detail)) => Self::Io { message, detail },
            SessionError::Vault(_) => Self::Storage { message },
        }
    }
}

fn data_key(bytes: Vec<u8>) -> Result<DataKey, CoreError> {
    let bytes = Zeroizing::new(bytes);
    DataKey::from_bytes(&bytes).map_err(|e| CoreError::Storage { message: e.to_string() })
}

/// One account, as lists show it (no secret).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountInfo {
    /// Stable id within the vault.
    pub id: u64,
    /// The service (may be empty).
    pub issuer: String,
    /// The account name at that service.
    pub account: String,
    /// What to show as the title: the issuer, or the account when there's none.
    pub title: String,
    /// Where its codes are used, for AutoFill (DM26): a bare domain in its ASCII form
    /// (`github.com`, `xn--bcher-kva.example`), as AutoFill matches it; empty when not set.
    pub website: String,
    /// The same website as the person reads it (`bücher.example`), for the Website field.
    pub website_display: String,
}

/// An account's current code.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CodeInfo {
    /// The account.
    pub id: u64,
    /// The digits in two groups (`123 456`, or `1234 5678` for 8 digits), for showing.
    pub display: String,
    /// The digits alone, for copying.
    pub digits: String,
    /// Seconds until the next code (1 to `period`).
    pub seconds_left: u32,
    /// Seconds each code lasts: 30 or 60. Rows with another period than most show their own
    /// countdown.
    pub period: u32,
}

/// What restoring from Settings did: "Added 2 accounts. 1 was already here."
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MergeResult {
    /// Accounts added.
    pub added: u32,
    /// Accounts already in the vault (the same setup key), not added again.
    pub already_here: u32,
}

/// A backup compared with this phone ([`Vault::check_backup`]).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BackupCheck {
    /// How many accounts the backup holds.
    pub in_backup: u32,
    /// How many accounts this phone has.
    pub on_phone: u32,
    /// The ids of this phone's accounts that aren't in the backup ("3 accounts on this phone
    /// aren't in it."); empty when it has them all.
    pub missing: Vec<u64>,
}

/// What a scanned camera frame held ([`Vault::scan_frame`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ScanResult {
    /// No QR code that could be read: keep scanning.
    Nothing,
    /// A QR code that isn't a two-factor setup code: keep scanning, and after a few seconds
    /// on it say so.
    NotASetupCode,
    /// A setup code, added as this account.
    Added {
        /// The new account's id.
        id: u64,
    },
}

/// Whether a backup is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BackupNeed {
    /// Every account is in a backup (or there are none).
    None,
    /// There has never been a backup: required now (decision D30).
    First,
    /// Accounts changed since the last backup.
    Stale,
}

/// A new random data key for a new vault (32 bytes), to wrap with the platform's key and
/// then pass to [`VaultStore::create`]. Wipe the returned bytes once both are done. (The
/// buffer UniFFI hands over is freed without being wiped: a known, in-process limit.)
///
/// # Errors
/// The system's random source failed.
#[uniffi::export]
pub fn new_data_key() -> Result<Vec<u8>, CoreError> {
    let key = DataKey::generate().map_err(|e| CoreError::Storage { message: e.to_string() })?;
    Ok(key.as_bytes().to_vec())
}

/// The domain a Website field stores for what was typed or pasted, in its ASCII form
/// (`https://www.GitHub.com/x` is `github.com`, `bücher.example` is `xn--bcher-kva.example`;
/// empty is none), so the form can check it as the person types. Show the field as typed,
/// or [`display_website`] of the result.
///
/// # Errors
/// [`CoreError::InvalidEdit`] with "Enter a website like github.com.".
#[uniffi::export]
pub fn normalise_website(input: String) -> Result<String, CoreError> {
    halite_mobile::website::normalise(&input).map_err(|e| CoreError::InvalidEdit { message: e.to_string() })
}

/// A stored website as the person reads it (`xn--bcher-kva.example` is `bücher.example`).
#[must_use]
#[uniffi::export]
pub fn display_website(domain: String) -> String {
    halite_mobile::website::display(&domain)
}

fn info(a: &halite_mobile::Account) -> AccountInfo {
    AccountInfo {
        id: a.id,
        issuer: a.issuer.clone(),
        account: a.account.clone(),
        title: a.title().to_owned(),
        website: a.website.clone(),
        website_display: halite_mobile::website::display(&a.website),
    }
}

fn utf8(bytes: Vec<u8>) -> Result<Zeroizing<String>, CoreError> {
    let bytes = Zeroizing::new(bytes);
    std::str::from_utf8(&bytes)
        .map(|s| Zeroizing::new(s.to_owned()))
        .map_err(|_| CoreError::InvalidLink { message: "That isn't text.".into() })
}

/// The accounts read from a backup file, waiting to become a new vault.
#[derive(uniffi::Object)]
pub struct BackupContents {
    accounts: Mutex<Option<Accounts>>,
}

#[uniffi::export]
impl BackupContents {
    /// How many accounts the backup holds.
    #[must_use]
    pub fn count(&self) -> u32 {
        lock(&self.accounts).as_ref().map_or(0, |a| u32::try_from(a.items().len()).unwrap_or(u32::MAX))
    }
}

/// Reads a backup file with its passphrase as UTF-8 bytes (so the native side can wipe its
/// copy; Argon2id: call it off the UI thread). Check this before making a new key, then
/// pass it to [`VaultStore::create_restored`].
///
/// # Errors
/// [`CoreError::WrongPassphrase`], or the file isn't a backup.
#[uniffi::export]
pub fn open_backup(file: Vec<u8>, passphrase: Vec<u8>) -> Result<Arc<BackupContents>, CoreError> {
    let passphrase = utf8(passphrase)
        .map_err(|_| CoreError::WrongPassphrase { message: "That passphrase isn't text.".into() })?;
    let accounts = halite_mobile::session::read_backup(&file, &passphrase)?;
    Ok(Arc::new(BackupContents { accounts: Mutex::new(Some(accounts)) }))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Where a vault lives (a directory in the app's private storage).
#[derive(uniffi::Object)]
pub struct VaultStore {
    store: Store,
}

#[uniffi::export]
impl VaultStore {
    /// The vault in `dir`.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(dir: String) -> Arc<Self> {
        Arc::new(Self { store: Store::new(dir) })
    }

    /// Whether a vault has been set up here.
    #[must_use]
    pub fn exists(&self) -> bool {
        self.store.exists()
    }

    /// The data key as the platform wrapped it, to unwrap behind the prompt.
    ///
    /// # Errors
    /// [`CoreError::NoVault`], or the file can't be read.
    pub fn wrapped_key(&self) -> Result<Vec<u8>, CoreError> {
        let stored = self.store.load().map_err(SessionError::Vault)?.ok_or(SessionError::NoVault)?;
        Ok(stored.sealed_key)
    }

    /// A new empty vault, encrypted with `data_key` (from [`new_data_key`]); `wrapped_key`
    /// is that key as the platform wrapped it. Returns it unlocked.
    ///
    /// # Errors
    /// Writing the files failed.
    pub fn create(&self, data_key: Vec<u8>, wrapped_key: Vec<u8>) -> Result<Arc<Vault>, CoreError> {
        let v = OpenVault::create(self.store.clone(), self::data_key(data_key)?, &wrapped_key)?;
        Ok(Arc::new(Vault { inner: Mutex::new(Some(v)) }))
    }

    /// A new vault holding a backup's accounts (replacing any vault here). Returns it unlocked.
    ///
    /// # Errors
    /// The backup was already used, or writing the files failed.
    pub fn create_restored(
        &self,
        data_key: Vec<u8>,
        wrapped_key: Vec<u8>,
        backup: Arc<BackupContents>,
    ) -> Result<Arc<Vault>, CoreError> {
        // Used up only once the vault is written, so a failure can be retried.
        let mut held = lock(&backup.accounts);
        let accounts = held.as_ref().ok_or_else(already_restored)?.clone();
        let v = OpenVault::create_restored(
            self.store.clone(),
            self::data_key(data_key)?,
            &wrapped_key,
            accounts,
        )?;
        held.take();
        Ok(Arc::new(Vault { inner: Mutex::new(Some(v)) }))
    }

    /// Opens the vault with its data key (unwrapped behind the prompt).
    ///
    /// # Errors
    /// [`CoreError::WrongKeyOrDamaged`] or [`CoreError::NoVault`].
    pub fn open(&self, data_key: Vec<u8>) -> Result<Arc<Vault>, CoreError> {
        let v = OpenVault::open(self.store.clone(), self::data_key(data_key)?)?;
        Ok(Arc::new(Vault { inner: Mutex::new(Some(v)) }))
    }

    /// Deletes the vault (after the person confirmed: the accounts are gone unless backed up).
    ///
    /// # Errors
    /// Deleting failed.
    pub fn delete(&self) -> Result<(), CoreError> {
        self.store.delete().map_err(|e| SessionError::Vault(e).into())
    }
}

/// An unlocked vault. [`Vault::lock`] wipes the key and the accounts; every call after
/// that fails with [`CoreError::Locked`].
#[derive(uniffi::Object)]
pub struct Vault {
    inner: Mutex<Option<OpenVault>>,
}

impl Vault {
    fn with<T>(&self, f: impl FnOnce(&mut OpenVault) -> Result<T, SessionError>) -> Result<T, CoreError> {
        let mut inner = lock(&self.inner);
        let v = inner.as_mut().ok_or_else(|| CoreError::Locked { message: "Halite is locked.".into() })?;
        f(v).map_err(CoreError::from)
    }
}

#[uniffi::export]
impl Vault {
    /// The accounts matching `query` (all for an empty one), in the order they were added.
    ///
    /// # Errors
    /// [`CoreError::Locked`].
    pub fn accounts(&self, query: String) -> Result<Vec<AccountInfo>, CoreError> {
        self.with(|v| Ok(v.accounts().matching(&query).into_iter().map(info).collect()))
    }

    /// The accounts to suggest on a page at `host` (AutoFill, DM26): those whose website is
    /// that domain or a parent of it (`github.com` for `gist.github.com`). Accounts without
    /// a website are never suggested.
    ///
    /// # Errors
    /// [`CoreError::Locked`].
    pub fn accounts_for_host(&self, host: String) -> Result<Vec<AccountInfo>, CoreError> {
        self.with(|v| Ok(v.accounts().for_host(&host).into_iter().map(info).collect()))
    }

    /// Sets an account's website from what the person typed or pasted (a URL keeps only its
    /// domain); empty clears it.
    ///
    /// # Errors
    /// [`CoreError::InvalidEdit`] ("Enter a website like github.com.", or it's gone), or
    /// saving failed.
    pub fn set_website(&self, id: u64, website: String) -> Result<(), CoreError> {
        self.with(|v| v.set_website(id, &website))
    }

    /// Every account's code at `unix_time` (seconds).
    ///
    /// # Errors
    /// [`CoreError::Locked`].
    pub fn codes(&self, unix_time: u64) -> Result<Vec<CodeInfo>, CoreError> {
        self.with(|v| {
            Ok(v.accounts()
                .items()
                .iter()
                .map(|a| {
                    let c = a.code_at(unix_time);
                    CodeInfo {
                        id: a.id,
                        display: c.display,
                        digits: c.digits,
                        seconds_left: u32::try_from(c.seconds_left).unwrap_or(30),
                        period: u32::try_from(c.period).unwrap_or(30),
                    }
                })
                .collect())
        })
    }

    /// Adds an account from a pasted `otpauth://` link, as UTF-8 bytes (so the native side
    /// can wipe its copy). Returns its id.
    ///
    /// # Errors
    /// [`CoreError::InvalidLink`], or saving failed (then nothing changed).
    pub fn add_link(&self, link: Vec<u8>) -> Result<u64, CoreError> {
        let link = utf8(link)?;
        self.with(|v| v.add_uri(&link))
    }

    /// Looks for a setup QR code in a camera frame's brightness plane (the Y of YUV) and,
    /// if there is one, adds its account. The link (it holds the secret) never leaves Rust.
    /// Returns the new account's id, or `None` when the frame has no setup code (keep
    /// scanning).
    ///
    /// # Errors
    /// The code's link is refused ([`CoreError::InvalidLink`], e.g. already added), or
    /// saving failed.
    pub fn add_from_frame(
        &self,
        luma: Vec<u8>,
        width: u32,
        height: u32,
        row_stride: u32,
    ) -> Result<Option<u64>, CoreError> {
        let luma = Zeroizing::new(luma);
        let frame = Frame {
            width: width as usize,
            height: height as usize,
            row_stride: row_stride as usize,
            luma: &luma,
        };
        match qr::find_otpauth(&frame) {
            Some(link) => self.with(|v| v.add_uri(&link)).map(Some),
            None => Ok(None),
        }
    }

    /// A camera frame from the scanner (vault.md §4): adds the setup code it shows, or says
    /// there's another kind of QR code (after a few seconds on one, the scanner says "That QR
    /// code isn't a two-factor setup code."), or nothing readable. Same frame format as
    /// [`Vault::add_from_frame`].
    ///
    /// # Errors
    /// The setup code's link is refused ([`CoreError::InvalidLink`], e.g. already added), or
    /// saving failed.
    pub fn scan_frame(
        &self,
        luma: Vec<u8>,
        width: u32,
        height: u32,
        row_stride: u32,
    ) -> Result<ScanResult, CoreError> {
        let luma = Zeroizing::new(luma);
        let frame = Frame {
            width: width as usize,
            height: height as usize,
            row_stride: row_stride as usize,
            luma: &luma,
        };
        match qr::scan(&frame) {
            qr::Scan::Setup(link) => self.with(|v| v.add_uri(&link)).map(|id| ScanResult::Added { id }),
            qr::Scan::OtherCode => Ok(ScanResult::NotASetupCode),
            qr::Scan::Nothing => Ok(ScanResult::Nothing),
        }
    }

    /// Renames an account.
    ///
    /// # Errors
    /// [`CoreError::InvalidEdit`], or saving failed (then nothing changed).
    pub fn edit(&self, id: u64, issuer: String, account: String) -> Result<(), CoreError> {
        self.with(|v| v.edit(id, &issuer, &account))
    }

    /// Deletes an account (after the person confirmed).
    ///
    /// # Errors
    /// [`CoreError::InvalidEdit`] (it's gone), or saving failed.
    pub fn remove(&self, id: u64) -> Result<(), CoreError> {
        self.with(|v| v.remove(id))
    }

    /// Restoring from Settings (DM13): adds the backup's accounts that aren't here yet. A
    /// duplicate is the same setup key, whatever its names.
    ///
    /// # Errors
    /// [`CoreError::Backup`] if this backup was already used, [`CoreError::Locked`], or
    /// saving failed (then nothing changed).
    pub fn merge_backup(&self, backup: Arc<BackupContents>) -> Result<MergeResult, CoreError> {
        // Used up only once merged, so a locked vault or a failed save can be retried.
        let mut held = lock(&backup.accounts);
        let accounts = held.as_ref().ok_or_else(already_restored)?;
        let merged = self.with(|v| v.merge(accounts))?;
        held.take();
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(MergeResult { added: count(merged.added), already_here: count(merged.skipped) })
    }

    /// "Check backup file" (DM29, vault.md §7a): compares a backup opened with
    /// [`open_backup`] with this phone's accounts, by setup key as when merging (DM13), and
    /// changes nothing. The backup stays usable (for [`Vault::merge_backup`] too).
    ///
    /// # Errors
    /// [`CoreError::Backup`] if this backup was already merged, or [`CoreError::Locked`].
    pub fn check_backup(&self, backup: Arc<BackupContents>) -> Result<BackupCheck, CoreError> {
        let held = lock(&backup.accounts);
        let accounts = held.as_ref().ok_or_else(already_restored)?;
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        self.with(|v| {
            let here = v.accounts();
            Ok(BackupCheck {
                in_backup: count(accounts.items().len()),
                on_phone: count(here.items().len()),
                missing: here.missing_from(accounts),
            })
        })
    }

    /// Whether a backup is due.
    ///
    /// # Errors
    /// [`CoreError::Locked`].
    pub fn backup_need(&self) -> Result<BackupNeed, CoreError> {
        self.with(|v| {
            Ok(match v.backup_need() {
                halite_mobile::BackupNeed::None => BackupNeed::None,
                halite_mobile::BackupNeed::First => BackupNeed::First,
                halite_mobile::BackupNeed::Stale => BackupNeed::Stale,
            })
        })
    }

    /// An encrypted backup of every account, with the passphrase as UTF-8 bytes (Argon2id:
    /// call it off the UI thread). Call [`Vault::backup_done`] once the file is safely saved.
    ///
    /// # Errors
    /// [`CoreError::Backup`] (e.g. a passphrase under 12 characters), [`CoreError::Locked`].
    pub fn backup(&self, passphrase: Vec<u8>) -> Result<Vec<u8>, CoreError> {
        let passphrase = utf8(passphrase)
            .map_err(|_| CoreError::Backup { message: "That passphrase isn't text.".into() })?;
        // A copy of the accounts, so the slow part doesn't hold the lock.
        let accounts = self.with(|v| Ok(v.accounts().clone()))?;
        halite_mobile::backup::create(&accounts, &passphrase).map_err(|e| SessionError::Backup(e).into())
    }

    /// Records that a backup with every current account was saved.
    ///
    /// # Errors
    /// [`CoreError::Locked`], or writing the marker failed.
    pub fn backup_done(&self) -> Result<(), CoreError> {
        self.with(|v| v.backup_done())
    }

    /// Re-reads the vault if another process saved it since (on iOS, the AutoFill extension
    /// and the app share it): call when the app comes to the foreground. Ids of unchanged or
    /// renamed accounts stay the same. Returns whether anything changed, so the list refreshes.
    /// Changes (add, edit, website, delete, merge) already re-read first by themselves.
    ///
    /// # Errors
    /// [`CoreError::Locked`]; or the vault was deleted or replaced meanwhile: lock then.
    pub fn reload_if_changed(&self) -> Result<bool, CoreError> {
        self.with(OpenVault::reload_if_changed)
    }

    /// Locks: the data key and the accounts are wiped from memory.
    pub fn lock(&self) {
        *lock(&self.inner) = None;
    }

    /// Whether [`Vault::lock`] was called.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        lock(&self.inner).is_none()
    }
}

fn already_restored() -> CoreError {
    CoreError::Backup { message: "This backup was already restored.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "otpauth://totp/GitHub:me@example.net?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";
    const PASS: &str = "correct horse battery staple";

    fn store(dir: &tempfile::TempDir) -> Arc<VaultStore> {
        VaultStore::new(dir.path().join("vault").to_string_lossy().into_owned())
    }

    #[test]
    fn a_storage_failure_keeps_the_system_text_off_the_screen() {
        let os = "Permission denied (os error 13)".to_owned();
        let e = CoreError::from(SessionError::Vault(VaultError::Io(os.clone())));
        let CoreError::Io { message, detail } = e else { panic!("an Io failure is its own kind: {e:?}") };
        assert_eq!(message, "Couldn't read or write the vault.");
        assert!(!message.contains("os error"), "the system's text never reaches the message");
        assert_eq!(detail, os, "the system's text stays for the local log");
        assert!(matches!(
            CoreError::from(SessionError::Vault(VaultError::Malformed)),
            CoreError::Storage { .. }
        ));
    }

    #[test]
    fn the_native_flow_create_lock_unlock() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        assert!(!s.exists());
        let key = new_data_key().unwrap();
        assert_eq!(key.len(), 32);
        let v = s.create(key.clone(), b"wrapped by the Keystore".to_vec()).unwrap();
        let id = v.add_link(LINK.as_bytes().to_vec()).unwrap();
        assert_eq!(v.backup_need().unwrap(), BackupNeed::First);
        let accounts = v.accounts(String::new()).unwrap();
        assert_eq!(accounts[0].title, "GitHub");
        assert_eq!(v.codes(59).unwrap()[0].id, id);
        assert!(matches!(v.add_link(b"https://example.net".to_vec()), Err(CoreError::InvalidLink { .. })));

        v.lock();
        assert!(v.is_locked());
        assert!(matches!(v.accounts(String::new()), Err(CoreError::Locked { .. })));

        assert_eq!(s.wrapped_key().unwrap(), b"wrapped by the Keystore");
        let v = s.open(key).unwrap();
        assert_eq!(v.accounts("git".into()).unwrap().len(), 1);
        assert!(matches!(s.open(new_data_key().unwrap()), Err(CoreError::WrongKeyOrDamaged { .. })));
    }

    #[test]
    fn the_app_sees_what_its_autofill_extension_saved() {
        let dir = tempfile::tempdir().unwrap();
        let key = new_data_key().unwrap();
        let app = store(&dir).create(key.clone(), b"w".to_vec()).unwrap();
        let id = app.add_link(LINK.as_bytes().to_vec()).unwrap();
        let ext = store(&dir).open(key).unwrap();
        assert!(!app.reload_if_changed().unwrap());
        ext.set_website(id, "github.com".into()).unwrap();
        assert!(app.reload_if_changed().unwrap());
        assert_eq!(app.accounts(String::new()).unwrap()[0].website, "github.com");
        assert_eq!(app.accounts(String::new()).unwrap()[0].id, id);
        app.lock();
        assert!(matches!(app.reload_if_changed(), Err(CoreError::Locked { .. })));
    }

    #[test]
    fn websites_for_autofill() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        let key = new_data_key().unwrap();
        let v = s.create(key.clone(), b"w".to_vec()).unwrap();
        let id = v.add_link(LINK.as_bytes().to_vec()).unwrap();
        assert!(v.accounts_for_host("github.com".into()).unwrap().is_empty(), "none until set");
        assert!(
            matches!(v.set_website(id, "not a site".into()), Err(CoreError::InvalidEdit { message }) if message == "Enter a website like github.com.")
        );
        v.set_website(id, "https://github.com/login".into()).unwrap();
        assert_eq!(v.accounts(String::new()).unwrap()[0].website, "github.com");
        assert_eq!(v.accounts_for_host("gist.github.com".into()).unwrap()[0].id, id);
        assert!(
            v.accounts_for_host("github.com.evil.example".into()).unwrap().is_empty(),
            "a look-alike domain gets nothing"
        );
        assert_eq!(normalise_website(" WWW.GitHub.com/ ".into()).unwrap(), "github.com");
        assert_eq!(normalise_website(String::new()).unwrap(), "");
        assert!(matches!(normalise_website("x".into()), Err(CoreError::InvalidEdit { .. })));

        // Any script: stored and matched in ASCII, shown as typed.
        v.set_website(id, "bücher.example".into()).unwrap();
        let info = &v.accounts(String::new()).unwrap()[0];
        assert_eq!(
            (info.website.as_str(), info.website_display.as_str()),
            ("xn--bcher-kva.example", "bücher.example")
        );
        assert_eq!(v.accounts_for_host("shop.xn--bcher-kva.example".into()).unwrap().len(), 1);
        assert_eq!(display_website("xn--bcher-kva.example".into()), "bücher.example");

        // Saved: it's there after locking and unlocking.
        v.lock();
        let v = s.open(key).unwrap();
        assert_eq!(v.accounts(String::new()).unwrap()[0].website, "xn--bcher-kva.example");
    }

    #[test]
    fn a_backup_restores_into_a_new_vault() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        let v = s.create(new_data_key().unwrap(), b"w".to_vec()).unwrap();
        v.add_link(LINK.as_bytes().to_vec()).unwrap();
        assert!(matches!(v.backup(b"short".to_vec()), Err(CoreError::Backup { .. })));
        let file = v.backup(PASS.as_bytes().to_vec()).unwrap();
        v.backup_done().unwrap();
        assert_eq!(v.backup_need().unwrap(), BackupNeed::None);

        assert!(matches!(
            open_backup(file.clone(), b"not the passphrase".to_vec()),
            Err(CoreError::WrongPassphrase { .. })
        ));
        let contents = open_backup(file, PASS.as_bytes().to_vec()).unwrap();
        assert_eq!(contents.count(), 1);
        let other = VaultStore::new(dir.path().join("new").to_string_lossy().into_owned());
        let v = other.create_restored(new_data_key().unwrap(), b"w2".to_vec(), contents.clone()).unwrap();
        assert_eq!(v.accounts(String::new()).unwrap().len(), 1);
        assert!(
            other.create_restored(new_data_key().unwrap(), b"w3".to_vec(), contents).is_err(),
            "used once"
        );
    }

    #[test]
    fn restoring_from_settings_merges_skipping_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        let v = s.create(new_data_key().unwrap(), b"w".to_vec()).unwrap();
        v.add_link(LINK.as_bytes().to_vec()).unwrap();
        v.add_link(b"otpauth://totp/Fernmail:ops?secret=KRSXG5CTMVRXEZLU".to_vec()).unwrap();
        let file = v.backup(PASS.as_bytes().to_vec()).unwrap();
        v.backup_done().unwrap();

        // Another phone with GitHub renamed: the same setup key, so it's already here.
        let other = VaultStore::new(dir.path().join("other").to_string_lossy().into_owned());
        let w = other.create(new_data_key().unwrap(), b"w2".to_vec()).unwrap();
        w.add_link(b"otpauth://totp/GitHub%20Work:me?secret=JBSWY3DPEHPK3PXP".to_vec()).unwrap();
        let contents = open_backup(file, PASS.as_bytes().to_vec()).unwrap();
        assert_eq!(w.merge_backup(contents.clone()).unwrap(), MergeResult { added: 1, already_here: 1 });
        let titles: Vec<_> = w.accounts(String::new()).unwrap().into_iter().map(|a| a.title).collect();
        assert_eq!(titles, ["GitHub Work", "Fernmail"]);
        assert!(matches!(w.merge_backup(contents), Err(CoreError::Backup { .. })), "used once");
    }

    #[test]
    fn checking_a_backup_names_the_accounts_it_lacks_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let v = store(&dir).create(new_data_key().unwrap(), b"w".to_vec()).unwrap();
        v.add_link(LINK.as_bytes().to_vec()).unwrap();
        let file = v.backup(PASS.as_bytes().to_vec()).unwrap();
        // After the backup: GitHub renamed (the same setup key, so still in it), and two new.
        let github = v.accounts(String::new()).unwrap()[0].id;
        v.edit(github, "GitHub Work".into(), "me".into()).unwrap();
        let fernmail = v.add_link(b"otpauth://totp/Fernmail:ops?secret=KRSXG5CTMVRXEZLU".to_vec()).unwrap();
        let cloud = v.add_link(b"otpauth://totp/Cloud:me?secret=MFRGGZDFMZTWQ2LK".to_vec()).unwrap();
        let contents = open_backup(file, PASS.as_bytes().to_vec()).unwrap();

        let check = v.check_backup(contents.clone()).unwrap();
        assert_eq!(check, BackupCheck { in_backup: 1, on_phone: 3, missing: vec![fernmail, cloud] });
        assert_eq!(v.accounts(String::new()).unwrap().len(), 3, "nothing changed");
        assert_eq!(v.check_backup(contents.clone()).unwrap(), check, "and it can be checked again");

        // Up to date: nothing missing.
        let full =
            open_backup(v.backup(PASS.as_bytes().to_vec()).unwrap(), PASS.as_bytes().to_vec()).unwrap();
        assert_eq!(v.check_backup(full).unwrap().missing, Vec::<u64>::new(), "up to date");

        // The checked backup can still be merged; once merged, it's used up.
        assert_eq!(v.merge_backup(contents.clone()).unwrap(), MergeResult { added: 0, already_here: 1 });
        assert!(matches!(v.check_backup(contents.clone()), Err(CoreError::Backup { .. })));
        v.lock();
        assert!(matches!(v.check_backup(contents), Err(CoreError::Backup { .. } | CoreError::Locked { .. })));
    }

    #[test]
    fn a_merge_that_fails_leaves_the_backup_for_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        let key = new_data_key().unwrap();
        let v = s.create(key.clone(), b"w".to_vec()).unwrap();
        v.add_link(LINK.as_bytes().to_vec()).unwrap();
        let contents =
            open_backup(v.backup(PASS.as_bytes().to_vec()).unwrap(), PASS.as_bytes().to_vec()).unwrap();

        let other = VaultStore::new(dir.path().join("other").to_string_lossy().into_owned());
        let other_key = new_data_key().unwrap();
        let w = other.create(other_key.clone(), b"w2".to_vec()).unwrap();
        w.lock();
        assert!(matches!(w.merge_backup(contents.clone()), Err(CoreError::Locked { .. })));
        let w = other.open(other_key).unwrap();
        assert_eq!(w.merge_backup(contents).unwrap(), MergeResult { added: 1, already_here: 0 });
    }

    /// `text` as a QR code, black on white, 4 pixels per module, with a quiet zone; and its side.
    fn qr_frame(text: &str) -> (Vec<u8>, u32) {
        let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
        let (modules, colors) = (code.width(), code.to_colors());
        let scale = 4;
        let size = (modules + 8) * scale;
        let mut luma = vec![255u8; size * size];
        for (i, c) in colors.iter().enumerate() {
            if *c == qrcode::Color::Dark {
                let (mx, my) = (i % modules + 4, i / modules + 4);
                for dy in 0..scale {
                    let row = (my * scale + dy) * size;
                    luma[row + mx * scale..row + mx * scale + scale].fill(0);
                }
            }
        }
        (luma, u32::try_from(size).unwrap())
    }

    #[test]
    fn scanning_tells_a_setup_code_from_other_codes_and_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let v = store(&dir).create(new_data_key().unwrap(), b"w".to_vec()).unwrap();
        assert_eq!(v.scan_frame(vec![255; 100], 10, 10, 10).unwrap(), ScanResult::Nothing);
        let (web, px) = qr_frame("https://example.net");
        assert_eq!(v.scan_frame(web, px, px, px).unwrap(), ScanResult::NotASetupCode);
        assert!(v.accounts(String::new()).unwrap().is_empty(), "nothing added for another code");
        let (setup, px) = qr_frame(LINK);
        let ScanResult::Added { id } = v.scan_frame(setup.clone(), px, px, px).unwrap() else {
            panic!("not added")
        };
        assert_eq!(v.accounts(String::new()).unwrap()[0].id, id);
        assert!(
            matches!(v.scan_frame(setup, px, px, px), Err(CoreError::InvalidLink { .. })),
            "already added"
        );
    }

    #[test]
    fn a_setup_qr_code_in_a_frame_adds_the_account() {
        // The code drawn black on white, 4 pixels per module, with a quiet zone.
        let code = qrcode::QrCode::new(LINK.as_bytes()).unwrap();
        let (modules, colors) = (code.width(), code.to_colors());
        let scale = 4;
        let size = (modules + 8) * scale;
        let mut luma = vec![255u8; size * size];
        for (i, c) in colors.iter().enumerate() {
            if *c == qrcode::Color::Dark {
                let (mx, my) = (i % modules + 4, i / modules + 4);
                for dy in 0..scale {
                    let row = (my * scale + dy) * size;
                    luma[row + mx * scale..row + mx * scale + scale].fill(0);
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let v = store(&dir).create(new_data_key().unwrap(), b"w".to_vec()).unwrap();
        let px = u32::try_from(size).unwrap();
        let id = v.add_from_frame(luma.clone(), px, px, px).unwrap().expect("found");
        assert_eq!(v.accounts(String::new()).unwrap()[0].id, id);
        assert!(
            matches!(v.add_from_frame(luma, px, px, px), Err(CoreError::InvalidLink { .. })),
            "already added"
        );
    }

    #[test]
    fn bad_keys_and_frames_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(store(&dir).create(vec![1, 2, 3], b"w".to_vec()).is_err(), "a key must be 32 bytes");
        assert!(matches!(store(&dir).wrapped_key(), Err(CoreError::NoVault { .. })));
        let v = store(&dir).create(new_data_key().unwrap(), b"w".to_vec()).unwrap();
        assert_eq!(v.add_from_frame(vec![255; 100], 10, 10, 10).unwrap(), None);
        assert_eq!(v.add_from_frame(vec![0; 10], 100, 100, 100).unwrap(), None, "sizes beyond the buffer");
        assert!(matches!(v.add_link(vec![0xff, 0xfe]), Err(CoreError::InvalidLink { .. })), "not UTF-8");
    }
}
