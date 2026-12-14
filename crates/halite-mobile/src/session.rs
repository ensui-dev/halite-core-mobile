//! An unlocked vault, without any UI or platform code: the native apps run the system
//! prompt and the Keystore / Keychain, unwrap the vault's data key with it, and hand the
//! key to [`OpenVault::open`]. From then on the key and the accounts live here, wiped from
//! memory when the vault is dropped (locked).
//!
//! Every change is made on a copy and saved before it replaces the accounts, so a failed
//! write changes nothing.
//!
//! **Two processes.** On iOS the app and its AutoFill extension open the same vault, and both
//! can change it. Each change takes the vault's lock, re-reads the file if the other process
//! saved since, applies the change to that, and saves, so neither undoes the other's change.
//! Ids stay valid across a re-read ([`OpenVault::reload_if_changed`]).

use std::fmt;

use crate::accounts::{Accounts, AddError, EditError, Merged};
use crate::backup::{self, BackupError};
use crate::vault::{self, DataKey, Store, VaultError};

/// What a vault file's bytes were when this process last read or wrote them.
fn fingerprint(file: &[u8]) -> [u8; 32] {
    let d = ring::digest::digest(&ring::digest::SHA256, file);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

/// Why a vault operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// Reading, writing or decrypting the vault (a wrong key is [`VaultError::Damaged`]).
    Vault(VaultError),
    /// The link was refused.
    Add(AddError),
    /// The edit was refused.
    Edit(EditError),
    /// The backup couldn't be made or read (a wrong passphrase is
    /// [`BackupError::WrongPassphraseOrDamaged`]).
    Backup(BackupError),
    /// There's no vault here yet.
    NoVault,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vault(e) => write!(f, "{e}"),
            Self::Add(e) => write!(f, "{e}"),
            Self::Edit(e) => write!(f, "{e}"),
            Self::Backup(e) => write!(f, "{e}"),
            Self::NoVault => f.write_str("There's no vault on this device yet."),
        }
    }
}

impl std::error::Error for SessionError {}

/// Whether a backup is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupNeed {
    /// Every account is in a backup (or there are none).
    None,
    /// There has never been a backup: required now (decision D30).
    First,
    /// Accounts changed since the last backup.
    Stale,
}

/// An unlocked vault.
pub struct OpenVault {
    store: Store,
    key: DataKey,
    accounts: Accounts,
    seen: [u8; 32],
}

impl fmt::Debug for OpenVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OpenVault({} accounts)", self.accounts.items().len())
    }
}

impl OpenVault {
    /// A new, empty vault in `store`, encrypted with `key`; `wrapped_key` is `key` as the
    /// platform wrapped it (stored as is, opened again only by the platform).
    ///
    /// # Errors
    /// Writing the files failed.
    pub fn create(store: Store, key: DataKey, wrapped_key: &[u8]) -> Result<Self, SessionError> {
        Self::create_with(store, key, wrapped_key, Accounts::default(), false)
    }

    /// A new vault holding a backup's accounts. They're all in that backup, so none is due.
    ///
    /// # Errors
    /// Writing the files failed.
    pub fn create_restored(
        store: Store,
        key: DataKey,
        wrapped_key: &[u8],
        accounts: Accounts,
    ) -> Result<Self, SessionError> {
        Self::create_with(store, key, wrapped_key, accounts, true)
    }

    fn create_with(
        store: Store,
        key: DataKey,
        wrapped_key: &[u8],
        accounts: Accounts,
        restored: bool,
    ) -> Result<Self, SessionError> {
        let file = vault::seal(&key, &accounts).map_err(SessionError::Vault)?;
        {
            let _lock = store.lock().map_err(SessionError::Vault)?;
            store.save(Some(wrapped_key), &file).map_err(SessionError::Vault)?;
        }
        if restored {
            store.set_backup_pending(false).map_err(SessionError::Vault)?;
        }
        // Anything sealed under an older key (e.g. a sign-in) can't be opened any more.
        let _ = std::fs::remove_file(store.signin_path());
        Ok(Self { store, key, accounts, seen: fingerprint(&file) })
    }

    /// Opens the vault in `store` with its data key (unwrapped by the platform).
    ///
    /// # Errors
    /// [`SessionError::NoVault`], or [`VaultError::Damaged`] for a wrong key or an altered file.
    pub fn open(store: Store, key: DataKey) -> Result<Self, SessionError> {
        let stored = store.load().map_err(SessionError::Vault)?.ok_or(SessionError::NoVault)?;
        let accounts = vault::open(&key, &stored.vault_file).map_err(SessionError::Vault)?;
        Ok(Self { store, key, accounts, seen: fingerprint(&stored.vault_file) })
    }

    /// Re-reads the vault file if another process (the app or its AutoFill extension) saved
    /// it since this one last read or wrote it. Ids of unchanged or renamed accounts stay the
    /// same. Returns whether anything was re-read, so the screens refresh.
    ///
    /// # Errors
    /// [`SessionError::NoVault`] when the vault was deleted meanwhile, or [`VaultError::Damaged`]
    /// when it was replaced under another key (start over or restore elsewhere): lock then.
    pub fn reload_if_changed(&mut self) -> Result<bool, SessionError> {
        let file = self.store.read_vault_file().map_err(SessionError::Vault)?.ok_or(SessionError::NoVault)?;
        let seen = fingerprint(&file);
        if seen == self.seen {
            return Ok(false);
        }
        let mut accounts = vault::open(&self.key, &file).map_err(SessionError::Vault)?;
        accounts.adopt_ids(&self.accounts);
        self.accounts = accounts;
        self.seen = seen;
        Ok(true)
    }

    /// The accounts.
    #[must_use]
    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    /// The data key (to seal other data with it, see [`vault::seal_blob`]).
    #[must_use]
    pub fn key(&self) -> &DataKey {
        &self.key
    }

    /// The vault's files.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    fn change<T>(
        &mut self,
        f: impl FnOnce(&mut Accounts) -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let _lock = self.store.lock().map_err(SessionError::Vault)?;
        // Apply the change to what's saved now, not to a copy another process has since
        // replaced (it would undo that process's change).
        self.reload_if_changed()?;
        let mut next = self.accounts.clone();
        let out = f(&mut next)?;
        let file = vault::seal(&self.key, &next).map_err(SessionError::Vault)?;
        self.store.save(None, &file).map_err(SessionError::Vault)?;
        self.accounts = next;
        self.seen = fingerprint(&file);
        self.store.set_backup_pending(true).map_err(SessionError::Vault)?;
        Ok(out)
    }

    /// Adds an account from an `otpauth://` link. Returns its id.
    ///
    /// # Errors
    /// The link is refused, or saving failed (then nothing changed).
    pub fn add_uri(&mut self, uri: &str) -> Result<u64, SessionError> {
        self.change(|a| a.add_uri(uri).map_err(SessionError::Add))
    }

    /// Renames an account.
    ///
    /// # Errors
    /// The names are refused, or saving failed (then nothing changed).
    pub fn edit(&mut self, id: u64, issuer: &str, account: &str) -> Result<(), SessionError> {
        self.change(|a| a.edit(id, issuer, account).map_err(SessionError::Edit))
    }

    /// Sets an account's website (DM26) from what the person typed or pasted; empty clears it.
    ///
    /// # Errors
    /// The account is gone, it isn't a website, or saving failed (then nothing changed).
    pub fn set_website(&mut self, id: u64, website: &str) -> Result<(), SessionError> {
        self.change(|a| a.set_website(id, website).map_err(SessionError::Edit))
    }

    /// Deletes an account (after the person confirmed).
    ///
    /// # Errors
    /// The account is gone, or saving failed (then nothing changed).
    pub fn remove(&mut self, id: u64) -> Result<(), SessionError> {
        self.change(|a| if a.remove(id) { Ok(()) } else { Err(SessionError::Edit(EditError::Gone)) })
    }

    /// Adds a backup's accounts that aren't here yet (restoring from Settings, DM13).
    /// Nothing is written when there's nothing new.
    ///
    /// # Errors
    /// Saving failed (then nothing changed).
    pub fn merge(&mut self, backup: &Accounts) -> Result<Merged, SessionError> {
        let mut probe = self.accounts.clone();
        let would = probe.merge(backup);
        if would.added == 0 {
            return Ok(would);
        }
        self.change(|a| Ok(a.merge(backup)))
    }

    /// Whether a backup is due.
    #[must_use]
    pub fn backup_need(&self) -> BackupNeed {
        let has_accounts = !self.accounts.items().is_empty();
        match (has_accounts && self.store.backup_pending(), self.store.backup_made()) {
            (false, _) => BackupNeed::None,
            (true, false) => BackupNeed::First,
            (true, true) => BackupNeed::Stale,
        }
    }

    /// An encrypted backup of every account (Argon2id: about a second; call it off the UI
    /// thread). Call [`OpenVault::backup_done`] once it's safely saved.
    ///
    /// # Errors
    /// A passphrase that's too short, or encryption failed.
    pub fn backup(&self, passphrase: &str) -> Result<Vec<u8>, SessionError> {
        backup::create(&self.accounts, passphrase).map_err(SessionError::Backup)
    }

    /// Records that a backup with every current account was saved.
    ///
    /// # Errors
    /// Writing the marker failed.
    pub fn backup_done(&self) -> Result<(), SessionError> {
        self.store.set_backup_pending(false).map_err(SessionError::Vault)
    }
}

/// The accounts in a backup file (Argon2id: call it off the UI thread).
///
/// # Errors
/// [`BackupError::WrongPassphraseOrDamaged`], or the file isn't a backup.
pub fn read_backup(file: &[u8], passphrase: &str) -> Result<Accounts, SessionError> {
    backup::restore(file, passphrase).map_err(SessionError::Backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URI: &str = "otpauth://totp/ACME:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    const OTHER: &str = "otpauth://totp/Fernmail:ops?secret=KRSXG5CTMVRXEZLU";
    const PASS: &str = "correct horse battery staple";

    fn key_copy(k: &DataKey) -> DataKey {
        DataKey::from_bytes(k.as_bytes()).unwrap()
    }

    /// The app and its AutoFill extension: two unlocked copies of one vault.
    fn two_copies() -> (tempfile::TempDir, Store, OpenVault, OpenVault) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("vault"));
        let key = DataKey::generate().unwrap();
        let mut app = OpenVault::create(store.clone(), key_copy(&key), b"w").unwrap();
        app.add_uri(URI).unwrap();
        app.add_uri(OTHER).unwrap();
        let ext = OpenVault::open(store.clone(), key_copy(&key)).unwrap();
        (dir, store, app, ext)
    }

    fn websites(v: &OpenVault) -> Vec<(String, String)> {
        v.accounts().items().iter().map(|a| (a.issuer.clone(), a.website.clone())).collect()
    }

    #[test]
    fn neither_process_undoes_the_others_change() {
        let (_dir, store, mut app, mut ext) = two_copies();
        let acme = app.accounts().items()[0].id;
        ext.set_website(acme, "acme.example").unwrap(); // [Remember] in the AutoFill sheet
        app.edit(acme, "ACME Corp", "jane").unwrap(); // the app, from its older copy
        let saved = OpenVault::open(store.clone(), key_copy(app.key())).unwrap();
        assert_eq!(saved.accounts().items()[0].issuer, "ACME Corp");
        assert_eq!(saved.accounts().items()[0].website, "acme.example", "the extension's change survives");
        assert_eq!(websites(&app), websites(&saved), "the app's copy is what's saved");
    }

    #[test]
    fn ids_stay_valid_after_the_other_process_changes_the_list() {
        let (_dir, _store, mut app, mut ext) = two_copies();
        let (acme, fernmail) = (app.accounts().items()[0].id, app.accounts().items()[1].id);
        app.remove(acme).unwrap();
        // The extension still shows both; Fernmail's id must still mean Fernmail.
        ext.set_website(fernmail, "fernmail.example").unwrap();
        assert_eq!(websites(&ext), [("Fernmail".into(), "fernmail.example".into())]);
        assert!(matches!(ext.set_website(acme, "acme.example"), Err(SessionError::Edit(EditError::Gone))));

        // A rename elsewhere keeps the id; an account added elsewhere gets a new one.
        ext.edit(fernmail, "Fernmail Ops", "ops").unwrap();
        let added = ext.add_uri(URI).unwrap();
        assert_ne!(added, acme, "a removed account's id is never reused");
        assert!(app.reload_if_changed().unwrap());
        let ids: Vec<u64> = app.accounts().items().iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(app.accounts().items()[0].id, fernmail, "renamed elsewhere, same id");
        assert_eq!(app.accounts().items()[0].issuer, "Fernmail Ops");
        assert!(!ids[1..].contains(&fernmail) && !ids.contains(&acme));
        assert!(!app.reload_if_changed().unwrap(), "nothing new");
    }

    #[test]
    fn reloading_after_start_over_elsewhere_fails_safely() {
        let (_dir, store, mut app, _ext) = two_copies();
        store.delete().unwrap();
        assert!(matches!(app.reload_if_changed(), Err(SessionError::NoVault)));
        let other = OpenVault::create(store.clone(), DataKey::generate().unwrap(), b"w2").unwrap();
        drop(other);
        assert!(matches!(app.reload_if_changed(), Err(SessionError::Vault(VaultError::Damaged))));
        assert!(app.add_uri(OTHER).is_err(), "and it writes nothing over the new vault");
    }

    #[test]
    fn concurrent_writers_lose_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("vault"));
        let key = DataKey::generate().unwrap();
        drop(OpenVault::create(store.clone(), key_copy(&key), b"w").unwrap());
        let writers: Vec<_> = (0..2u8)
            .map(|w| {
                let (store, key) = (store.clone(), key_copy(&key));
                std::thread::spawn(move || {
                    let mut v = OpenVault::open(store, key).unwrap();
                    for i in 0..15u8 {
                        let secret = halite_auth::totp::base32_encode(&[w, i, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7]);
                        v.add_uri(&format!("otpauth://totp/W{w}:n{i}?secret={secret}")).unwrap();
                    }
                })
            })
            .collect();
        for t in writers {
            t.join().unwrap();
        }
        let v = OpenVault::open(store.clone(), key_copy(&key)).unwrap();
        assert_eq!(v.accounts().items().len(), 30);
        let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("vault"))
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| std::path::Path::new(n).extension().is_some_and(|e| e.eq_ignore_ascii_case("tmp")))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn create_change_lock_and_open_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("vault"));
        let key = DataKey::generate().unwrap();
        let mut v = OpenVault::create(store.clone(), key_copy(&key), b"wrapped").unwrap();
        assert!(store.exists());
        assert_eq!(store.load().unwrap().unwrap().sealed_key, b"wrapped");
        assert_eq!(v.backup_need(), BackupNeed::None, "nothing to back up yet");

        let id = v.add_uri(URI).unwrap();
        assert!(matches!(v.add_uri(URI), Err(SessionError::Add(AddError::Duplicate))));
        assert_eq!(v.backup_need(), BackupNeed::First, "the first account: a backup is required");
        v.edit(id, "ACME Corp", "jane").unwrap();
        drop(v); // locked

        let v = OpenVault::open(store.clone(), key_copy(&key)).unwrap();
        assert_eq!(v.accounts().items()[0].issuer, "ACME Corp");
        assert!(matches!(
            OpenVault::open(store.clone(), DataKey::generate().unwrap()),
            Err(SessionError::Vault(VaultError::Damaged))
        ));
        let empty = Store::new(dir.path().join("none"));
        assert!(matches!(OpenVault::open(empty, key_copy(&key)), Err(SessionError::NoVault)));
    }

    #[test]
    fn backups_are_tracked_and_restore_into_a_new_vault() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("vault"));
        let mut v = OpenVault::create(store.clone(), DataKey::generate().unwrap(), b"w").unwrap();
        v.add_uri(URI).unwrap();
        let file = v.backup(PASS).unwrap();
        v.backup_done().unwrap();
        assert_eq!(v.backup_need(), BackupNeed::None);
        v.add_uri(OTHER).unwrap();
        assert_eq!(v.backup_need(), BackupNeed::Stale);

        // A new phone (or a new fingerprint): a new key, the accounts from the backup.
        assert!(matches!(read_backup(&file, "wrong passphrase!!"), Err(SessionError::Backup(_))));
        let restored = read_backup(&file, PASS).unwrap();
        let other = Store::new(dir.path().join("restored"));
        let v = OpenVault::create_restored(other, DataKey::generate().unwrap(), b"w2", restored).unwrap();
        assert_eq!(v.accounts().items().len(), 1);
        assert_eq!(v.backup_need(), BackupNeed::None, "it came from a backup");
    }

    #[test]
    fn a_failed_save_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("vault"));
        let mut v = OpenVault::create(store, DataKey::generate().unwrap(), b"w").unwrap();
        v.add_uri(URI).unwrap();
        // The vault's directory becomes a file: the next save can't write.
        std::fs::remove_dir_all(dir.path().join("vault")).unwrap();
        std::fs::write(dir.path().join("vault"), b"").unwrap();
        assert!(v.add_uri(OTHER).is_err());
        assert_eq!(v.accounts().items().len(), 1, "the failed change didn't happen");
    }
}
