//! The vault session: setup, unlock, lock, saving. UI-independent, so it's tested on the
//! desktop with the platform stand-in.
//!
//! Prompt-protected steps are split in two: `begin_*` asks the platform (the prompt
//! appears; the answer arrives later on another thread, through the callback) and
//! `finish_*` takes that answer on the event loop and changes the session. The data key
//! exists in memory only while unlocked; [`Session::lock`] drops it (and the accounts),
//! and both are wiped as they're dropped.

use std::fmt;
use std::sync::Arc;

use halite_app_core::vault::{self, Store};
use halite_app_core::{Accounts, AddError, BackupError, DataKey, EditError, VaultError};
use halite_app_platform::{AuthError, Availability, Platform, Prompt};

/// Where the session is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// No vault yet: offer setup.
    Setup,
    /// A vault exists and is locked.
    Locked,
    /// Unlocked: the accounts are in memory.
    Unlocked,
}

/// Why a session step failed, in words for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// The prompt didn't succeed (cancelled, invalidated key, no screen lock…).
    Auth(AuthError),
    /// Reading, decrypting or writing the vault failed.
    Vault(VaultError),
    /// The device has no secure screen lock.
    NoScreenLock,
    /// The platform failed outright.
    Platform(String),
    /// Adding an account was refused.
    Add(AddError),
    /// Renaming an account was refused.
    Edit(EditError),
    /// Making or restoring a backup failed.
    Backup(BackupError),
    /// The step needs an unlocked vault.
    NotUnlocked,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth(e) => e.fmt(f),
            Self::Vault(e) => e.fmt(f),
            Self::NoScreenLock => f.write_str("Set a screen lock (PIN, pattern or password) on this device first: Halite keeps your codes behind it."),
            Self::Platform(e) => write!(f, "Something went wrong on this device: {e}"),
            Self::Add(e) => e.fmt(f),
            Self::Edit(e) => e.fmt(f),
            Self::Backup(e) => e.fmt(f),
            Self::NotUnlocked => f.write_str("Unlock the vault first."),
        }
    }
}

impl std::error::Error for SessionError {}

impl SessionError {
    /// Whether the vault key is gone for good (new biometrics, or the screen lock was
    /// removed): only restoring a backup or starting over helps.
    #[must_use]
    pub fn key_lost(&self) -> bool {
        matches!(self, Self::Auth(AuthError::KeyInvalidated | AuthError::NoKey))
    }
}

/// What setup's prompt hands back: the new data key, its sealed form, and the accounts the
/// new vault starts with (none, or a restored backup's).
pub struct Created {
    key: DataKey,
    sealed: Vec<u8>,
    accounts: Accounts,
    restored: bool,
}

/// Whether the user should make a backup now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupNeed {
    /// Every account is in a backup (or there are none).
    None,
    /// There are accounts and no backup was ever made: required now (the owner's
    /// decision, since new biometrics invalidate the vault key).
    First,
    /// Accounts changed since the last backup.
    Stale,
}

struct Open {
    key: DataKey,
    accounts: Accounts,
    /// The Halite ID sign-in, if any.
    suite: Option<halite_app_net::Session>,
}

/// The sign-in file's first bytes.
const SIGNIN_MAGIC: &[u8; 4] = b"HALS";

/// The vault session.
pub struct Session {
    store: Store,
    platform: Arc<Platform>,
    open: Option<Open>,
}

const SETUP_PROMPT: Prompt<'static> =
    Prompt { title: "Protect your codes", subtitle: "Confirm it's you to create Halite's vault" };
const UNLOCK_PROMPT: Prompt<'static> = Prompt { title: "Unlock Halite", subtitle: "" };

impl Session {
    /// A session over the vault files in `store`.
    #[must_use]
    pub fn new(store: Store, platform: Arc<Platform>) -> Self {
        Self { store, platform, open: None }
    }

    /// Where the session is.
    #[must_use]
    pub fn phase(&self) -> Phase {
        if self.open.is_some() {
            Phase::Unlocked
        } else if self.store.exists() {
            Phase::Locked
        } else {
            Phase::Setup
        }
    }

    /// The accounts, while unlocked.
    #[must_use]
    pub fn accounts(&self) -> Option<&Accounts> {
        self.open.as_ref().map(|o| &o.accounts)
    }

    /// Setup, step 1: checks the screen lock, creates the keystore key and a data key, and
    /// asks the platform to seal it (the prompt appears). `done` gets the result, later.
    ///
    /// # Errors
    /// Before any prompt: no screen lock, or the platform failed.
    pub fn begin_setup(
        &self,
        done: impl FnOnce(Result<Created, SessionError>) + Send + 'static,
    ) -> Result<(), SessionError> {
        self.begin_setup_with(Accounts::default(), false, done)
    }

    /// Like [`Session::begin_setup`], starting the new vault with restored accounts.
    ///
    /// # Errors
    /// As [`Session::begin_setup`].
    pub fn begin_restore(
        &self,
        accounts: Accounts,
        done: impl FnOnce(Result<Created, SessionError>) + Send + 'static,
    ) -> Result<(), SessionError> {
        self.begin_setup_with(accounts, true, done)
    }

    fn begin_setup_with(
        &self,
        accounts: Accounts,
        restored: bool,
        done: impl FnOnce(Result<Created, SessionError>) + Send + 'static,
    ) -> Result<(), SessionError> {
        match self.platform.availability().map_err(|e| SessionError::Platform(e.0))? {
            Availability::Ready => {}
            Availability::NoScreenLock => return Err(SessionError::NoScreenLock),
            Availability::Unavailable => {
                return Err(SessionError::Platform(
                    "this device can't authenticate you for a protected key".into(),
                ));
            }
        }
        self.platform.create_key().map_err(|e| SessionError::Platform(e.0))?;
        let key = DataKey::generate().map_err(SessionError::Vault)?;
        let raw = *key.as_bytes();
        self.platform.seal(
            &raw,
            SETUP_PROMPT,
            Box::new(move |sealed| {
                done(
                    sealed
                        .map(|sealed| Created { key, sealed, accounts, restored })
                        .map_err(SessionError::Auth),
                );
            }),
        );
        Ok(())
    }

    /// Setup, step 2: saves the sealed key and an empty vault, and unlocks.
    ///
    /// # Errors
    /// Writing the files failed.
    pub fn finish_setup(&mut self, created: Created) -> Result<(), SessionError> {
        let file = vault::seal(&created.key, &created.accounts).map_err(SessionError::Vault)?;
        self.store.save(Some(&created.sealed), &file).map_err(SessionError::Vault)?;
        if created.restored {
            // Everything came from a backup: it's already backed up.
            self.store.set_backup_pending(false).map_err(SessionError::Vault)?;
        }
        // A new data key: a sign-in sealed under the old one can't be opened any more.
        let _ = std::fs::remove_file(self.store.signin_path());
        self.open = Some(Open { key: created.key, accounts: created.accounts, suite: None });
        Ok(())
    }

    /// Whether a backup is due (see [`BackupNeed`]).
    #[must_use]
    pub fn backup_need(&self) -> BackupNeed {
        let has_accounts = self.accounts().is_some_and(|a| !a.items().is_empty());
        match (has_accounts && self.store.backup_pending(), self.store.backup_made()) {
            (false, _) => BackupNeed::None,
            (true, false) => BackupNeed::First,
            (true, true) => BackupNeed::Stale,
        }
    }

    /// A copy of the accounts for a backup (encrypting it takes about a second, so the
    /// caller does that off the event loop with [`halite_app_core::backup::create`]).
    ///
    /// # Errors
    /// [`SessionError::NotUnlocked`].
    pub fn accounts_for_backup(&self) -> Result<Accounts, SessionError> {
        self.accounts().cloned().ok_or(SessionError::NotUnlocked)
    }

    /// Records that a backup with every current account was saved.
    ///
    /// # Errors
    /// Writing the marker failed.
    pub fn backup_done(&self) -> Result<(), SessionError> {
        self.store.set_backup_pending(false).map_err(SessionError::Vault)
    }

    /// Unlock, step 1: asks the platform to open the sealed key (the prompt appears).
    ///
    /// # Errors
    /// Before any prompt: no vault, or the files can't be read.
    pub fn begin_unlock(
        &self,
        done: impl FnOnce(Result<DataKey, SessionError>) + Send + 'static,
    ) -> Result<(), SessionError> {
        let stored = self
            .store
            .load()
            .map_err(SessionError::Vault)?
            .ok_or(SessionError::Vault(VaultError::Io("there is no vault yet".into())))?;
        self.platform.open(
            &stored.sealed_key,
            UNLOCK_PROMPT,
            Box::new(move |opened| {
                done(
                    opened
                        .map_err(SessionError::Auth)
                        .and_then(|bytes| DataKey::from_bytes(&bytes).map_err(SessionError::Vault)),
                );
            }),
        );
        Ok(())
    }

    /// Unlock, step 2: decrypts the vault with the opened key.
    ///
    /// # Errors
    /// The vault can't be read or decrypted.
    pub fn finish_unlock(&mut self, key: DataKey) -> Result<(), SessionError> {
        let stored = self
            .store
            .load()
            .map_err(SessionError::Vault)?
            .ok_or(SessionError::Vault(VaultError::Io("the vault disappeared".into())))?;
        let accounts = vault::open(&key, &stored.vault_file).map_err(SessionError::Vault)?;
        let suite = self.load_suite(&key);
        self.open = Some(Open { key, accounts, suite });
        Ok(())
    }

    /// The sign-in kept under `key`, if it opens. One that doesn't (sealed under an older
    /// key, e.g. before a restore) is deleted: the person signs in again.
    fn load_suite(&self, key: &DataKey) -> Option<halite_app_net::Session> {
        let path = self.store.signin_path();
        let file = std::fs::read(&path).ok()?;
        let session = vault::open_blob(key, SIGNIN_MAGIC, &file)
            .ok()
            .and_then(|plain| halite_app_net::Session::from_bytes(&plain));
        if session.is_none() {
            let _ = std::fs::remove_file(&path);
        }
        session
    }

    /// The Halite ID sign-in, while unlocked.
    #[must_use]
    pub fn suite(&self) -> Option<&halite_app_net::Session> {
        self.open.as_ref()?.suite.as_ref()
    }

    /// Keeps a new (or renewed) sign-in, encrypted under the vault's key; `None` signs out
    /// (the file is deleted).
    ///
    /// # Errors
    /// Not unlocked, or the file can't be written.
    pub fn set_suite(&mut self, session: Option<halite_app_net::Session>) -> Result<(), SessionError> {
        let open = self.open.as_mut().ok_or(SessionError::NotUnlocked)?;
        let path = self.store.signin_path();
        match &session {
            Some(s) => {
                let file =
                    vault::seal_blob(&open.key, SIGNIN_MAGIC, &s.to_bytes()).map_err(SessionError::Vault)?;
                vault::write_atomic(&path, &file).map_err(SessionError::Vault)?;
            }
            None => match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(SessionError::Vault(VaultError::Io(e.to_string()))),
            },
        }
        open.suite = session;
        Ok(())
    }

    /// Locks: the data key and the accounts leave memory (wiped as they're dropped).
    pub fn lock(&mut self) {
        self.open = None;
    }

    /// Changes the accounts and saves the vault, all or nothing: the change is made on a
    /// copy, which replaces the accounts only once it's safely on disk.
    fn change<T>(
        &mut self,
        f: impl FnOnce(&mut Accounts) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let open = self.open.as_mut().ok_or(SessionError::NotUnlocked)?;
        let mut next = open.accounts.clone();
        let out = f(&mut next)?;
        let file = vault::seal(&open.key, &next).map_err(SessionError::Vault)?;
        self.store.save(None, &file).map_err(SessionError::Vault)?;
        open.accounts = next;
        self.store.set_backup_pending(true).map_err(SessionError::Vault)?;
        Ok(out)
    }

    /// Adds an account from an `otpauth://` link and saves the vault.
    ///
    /// # Errors
    /// Locked, the link is refused, or saving failed (then nothing changes).
    pub fn add_uri(&mut self, uri: &str) -> Result<u64, SessionError> {
        self.change(|a| a.add_uri(uri).map_err(SessionError::Add))
    }

    /// Renames an account and saves the vault.
    ///
    /// # Errors
    /// Locked, the names are refused, or saving failed (then nothing changes).
    pub fn edit(&mut self, id: u64, issuer: &str, account: &str) -> Result<(), SessionError> {
        self.change(|a| a.edit(id, issuer, account).map_err(SessionError::Edit))
    }

    /// Deletes an account (after the user confirmed) and saves the vault.
    ///
    /// # Errors
    /// Locked, the account is gone, or saving failed (then nothing changes).
    pub fn remove(&mut self, id: u64) -> Result<(), SessionError> {
        self.change(|a| if a.remove(id) { Ok(()) } else { Err(SessionError::Edit(EditError::Gone)) })
    }

    /// Starts over: deletes the vault files and the keystore key (the accounts are gone
    /// unless a backup exists). Only after the user confirmed.
    ///
    /// # Errors
    /// Deleting failed.
    pub fn start_over(&mut self) -> Result<(), SessionError> {
        self.open = None;
        self.store.delete().map_err(SessionError::Vault)?;
        self.platform.delete_key().map_err(|e| SessionError::Platform(e.0))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const URI: &str = "otpauth://totp/ACME:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

    fn session(dir: &std::path::Path, platform: Arc<Platform>) -> Session {
        Session::new(Store::new(dir.join("vault")), platform)
    }

    /// The desktop stand-in answers prompts at once, on this thread.
    fn wait<T: Send + 'static>(
        f: impl FnOnce(Box<dyn FnOnce(Result<T, SessionError>) + Send>),
    ) -> Result<T, SessionError> {
        let (tx, rx) = mpsc::channel();
        f(Box::new(move |r| tx.send(r).unwrap()));
        rx.recv().unwrap()
    }

    #[test]
    fn setup_unlock_lock_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let platform = Arc::new(Platform::desktop());
        let mut s = session(dir.path(), platform.clone());
        assert_eq!(s.phase(), Phase::Setup);
        let created = wait(|d| s.begin_setup(d).unwrap()).unwrap();
        s.finish_setup(created).unwrap();
        assert_eq!(s.phase(), Phase::Unlocked);
        assert_eq!(s.accounts().unwrap().items().len(), 0);
        s.add_uri(URI).unwrap();
        assert!(matches!(s.add_uri(URI), Err(SessionError::Add(AddError::Duplicate))));
        s.lock();
        assert_eq!((s.phase(), s.accounts().is_none()), (Phase::Locked, true));
        assert_eq!(s.add_uri(URI).unwrap_err(), SessionError::NotUnlocked);

        // A new session (an app restart) over the same files and keystore.
        let mut again = session(dir.path(), platform);
        assert_eq!(again.phase(), Phase::Locked);
        let key = wait(|d| again.begin_unlock(d).unwrap()).unwrap();
        again.finish_unlock(key).unwrap();
        let accounts = again.accounts().unwrap();
        assert_eq!((accounts.items().len(), accounts.items()[0].issuer.as_str()), (1, "ACME"));
        let raw = std::fs::read(dir.path().join("vault/vault.hal")).unwrap();
        assert!(!raw.windows(4).any(|w| w == b"ACME"), "the file holds no plaintext");
    }

    #[test]
    fn edits_and_deletions_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let platform = Arc::new(Platform::desktop());
        let mut s = session(dir.path(), platform.clone());
        let created = wait(|d| s.begin_setup(d).unwrap()).unwrap();
        s.finish_setup(created).unwrap();
        let id = s.add_uri(URI).unwrap();
        let other = s.add_uri("otpauth://totp/Forgejo:jane?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        s.edit(id, "ACME Corp", "jane@acme").unwrap();
        assert_eq!(s.edit(id, "x", " "), Err(SessionError::Edit(EditError::EmptyName)));
        s.remove(other).unwrap();
        assert_eq!(s.remove(other), Err(SessionError::Edit(EditError::Gone)));
        s.lock();
        let mut again = session(dir.path(), platform);
        let key = wait(|d| again.begin_unlock(d).unwrap()).unwrap();
        again.finish_unlock(key).unwrap();
        let items = again.accounts().unwrap().items();
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].issuer.as_str(), items[0].account.as_str()), ("ACME Corp", "jane@acme"));
    }

    #[test]
    fn backups_are_tracked_and_restore_into_a_new_vault() {
        let dir = tempfile::tempdir().unwrap();
        let platform = Arc::new(Platform::desktop());
        let mut s = session(dir.path(), platform.clone());
        let created = wait(|d| s.begin_setup(d).unwrap()).unwrap();
        s.finish_setup(created).unwrap();
        assert_eq!(s.backup_need(), BackupNeed::None, "an empty vault needs no backup");
        s.add_uri(URI).unwrap();
        assert_eq!(s.backup_need(), BackupNeed::First, "the first account requires a backup");
        let file =
            halite_app_core::backup::create(&s.accounts_for_backup().unwrap(), "correct horse battery")
                .unwrap();
        s.backup_done().unwrap();
        assert_eq!(s.backup_need(), BackupNeed::None);
        s.add_uri("otpauth://totp/Forgejo:jane?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        assert_eq!(s.backup_need(), BackupNeed::Stale, "changes after a backup make it stale");

        // The key is lost: start over and restore the backup into a new vault.
        platform.delete_key().unwrap();
        s.start_over().unwrap();
        let restored = halite_app_core::backup::restore(&file, "correct horse battery").unwrap();
        let created = wait(|d| s.begin_restore(restored, d).unwrap()).unwrap();
        s.finish_setup(created).unwrap();
        assert_eq!(s.accounts().unwrap().items().len(), 1, "the backup had one account");
        assert_eq!(s.backup_need(), BackupNeed::None, "restored accounts count as backed up");
    }

    #[test]
    fn a_lost_key_and_starting_over() {
        let dir = tempfile::tempdir().unwrap();
        let platform = Arc::new(Platform::desktop());
        let mut s = session(dir.path(), platform.clone());
        let created = wait(|d| s.begin_setup(d).unwrap()).unwrap();
        s.finish_setup(created).unwrap();
        s.lock();
        platform.delete_key().unwrap(); // e.g. the screen lock was removed
        let err = wait(|d| s.begin_unlock(d).unwrap()).unwrap_err();
        assert!(err.key_lost(), "{err:?}");
        assert!(SessionError::Auth(AuthError::KeyInvalidated).key_lost());
        assert!(!SessionError::Auth(AuthError::Cancelled).key_lost());
        s.start_over().unwrap();
        assert_eq!(s.phase(), Phase::Setup);
        assert_eq!(platform.key_exists(), Ok(false));
    }
}
