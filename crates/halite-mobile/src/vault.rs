//! The vault: the accounts, encrypted at rest.
//!
//! **Keys.** A random 256-bit [`DataKey`] encrypts the vault. The data key itself is never
//! stored in the clear: the platform seals it with a hardware-backed key that needs the
//! user's fingerprint, face or PIN (`halite-app-platform`), and the app stores only that
//! sealed blob. Unlocking = the platform opens the blob, then [`open`] decrypts the vault.
//!
//! **File.** `HALV` magic, a format version, then a random 96-bit nonce and the
//! ChaCha20-Poly1305 ciphertext of the accounts, with the 8-byte header as associated data
//! (so it can't be changed undetected). A new nonce on every save.
//!
//! **Contents** (inside the encryption): a count, then per account the issuer, the account
//! name and the secret, each length-prefixed, then (format 2) how its codes are made: the
//! algorithm (0 SHA-1, 1 SHA-256, 2 SHA-512), the digits and the period, a byte each, then
//! (format 3) its website, length-prefixed (empty for none; DM26).
//! Format 1 files have no settings: every account is SHA-1, 6 digits, 30 s; formats 1 and 2
//! have no websites. Every length
//! is limited, so a damaged or hostile file is refused instead of exhausting memory.
//!
//! [`write_atomic`] replaces the file without ever leaving a half-written one behind.

use std::fmt;
use std::fs;
use std::io::Write as _;
use std::path::Path;

use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::accounts::Accounts;
use crate::otpauth::{Algorithm, CodeSettings, OtpAuth};
use crate::website::{self, MAX_WEBSITE};

/// The file's first bytes.
pub const MAGIC: &[u8; 4] = b"HALV";
/// The format this code writes (3: per-account websites; 2: code settings). Formats 1 and 2
/// still open.
pub const VERSION: u8 = 3;
/// The oldest format this code opens.
pub const OLDEST_VERSION: u8 = 1;
const HEADER_LEN: usize = 8;
const TAG_LEN: usize = 16;

/// Most accounts a vault may hold.
pub const MAX_ACCOUNTS: usize = 10_000;
/// Longest issuer or account name, in bytes.
pub const MAX_TEXT: usize = 1024;
/// Longest secret, in bytes (real ones are 10–64).
pub const MAX_SECRET: usize = 256;

/// The vault's encryption key: 32 random bytes, wiped from memory when dropped.
pub struct DataKey(Zeroizing<[u8; 32]>);

impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataKey(<redacted>)")
    }
}

impl DataKey {
    /// A new random key.
    ///
    /// # Errors
    /// When the system's random source fails.
    pub fn generate() -> Result<Self, VaultError> {
        let mut k = Zeroizing::new([0u8; 32]);
        SystemRandom::new().fill(&mut *k).map_err(|_| VaultError::Random)?;
        Ok(Self(k))
    }

    /// The key from its 32 bytes (as the platform returns them after opening the sealed key).
    ///
    /// # Errors
    /// [`VaultError::Malformed`] when it isn't 32 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VaultError> {
        let arr: [u8; 32] = bytes.try_into().map_err(|_| VaultError::Malformed)?;
        Ok(Self(Zeroizing::new(arr)))
    }

    /// The raw bytes, to hand to the platform for sealing.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn aead(&self) -> LessSafeKey {
        // 32 bytes is ChaCha20-Poly1305's key length, so this can't fail.
        LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &*self.0).expect("32-byte key"))
    }
}

/// Why a vault couldn't be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    /// Not a vault file.
    NotAVault,
    /// Written by a newer version of the app.
    UnsupportedVersion(u8),
    /// Wrong key, or the file was damaged or altered.
    Damaged,
    /// Decrypted, but the contents don't parse (or break a limit).
    Malformed,
    /// The system's random source failed.
    Random,
    /// Reading or writing the file failed.
    Io(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAVault => f.write_str("This isn't a Halite vault file."),
            Self::UnsupportedVersion(v) => {
                write!(f, "This vault was written by a newer version of Halite (format {v}); update the app.")
            }
            Self::Damaged => {
                f.write_str("The vault couldn't be decrypted: wrong key, or the file is damaged.")
            }
            Self::Malformed => f.write_str("The vault's contents are damaged."),
            Self::Random => f.write_str("The system's random number generator failed."),
            // The system's text stays in the variant, for a local log; never on screen.
            Self::Io(_) => f.write_str("Couldn't read or write the vault."),
        }
    }
}

impl std::error::Error for VaultError {}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    // Lengths are checked against the limits before writing, so they fit in u16.
    out.extend_from_slice(&u16::try_from(b.len()).unwrap_or(u16::MAX).to_le_bytes());
    out.extend_from_slice(b);
}

/// The plaintext contents (inside the encryption); also what backups hold.
pub(crate) fn serialise(accounts: &Accounts) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let items = accounts.items();
    if items.len() > MAX_ACCOUNTS {
        return Err(VaultError::Malformed);
    }
    let mut out = Zeroizing::new(Vec::with_capacity(4 + items.len() * 64));
    out.extend_from_slice(&u32::try_from(items.len()).map_err(|_| VaultError::Malformed)?.to_le_bytes());
    for a in items {
        if a.issuer.len() > MAX_TEXT
            || a.account.len() > MAX_TEXT
            || a.secret().len() > MAX_SECRET
            || a.website.len() > MAX_WEBSITE
        {
            return Err(VaultError::Malformed);
        }
        put_bytes(&mut out, a.issuer.as_bytes());
        put_bytes(&mut out, a.account.as_bytes());
        put_bytes(&mut out, a.secret());
        let algorithm = match a.settings.algorithm {
            Algorithm::Sha1 => 0,
            Algorithm::Sha256 => 1,
            Algorithm::Sha512 => 2,
        };
        out.extend_from_slice(&[algorithm, a.settings.digits, a.settings.period]);
        put_bytes(&mut out, a.website.as_bytes());
    }
    Ok(out)
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], VaultError> {
        if self.data.len() < n {
            return Err(VaultError::Malformed);
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(head)
    }

    fn bytes(&mut self, max: usize) -> Result<&'a [u8], VaultError> {
        let len =
            usize::from(u16::from_le_bytes(self.take(2)?.try_into().map_err(|_| VaultError::Malformed)?));
        if len > max {
            return Err(VaultError::Malformed);
        }
        self.take(len)
    }

    fn text(&mut self) -> Result<String, VaultError> {
        String::from_utf8(self.bytes(MAX_TEXT)?.to_vec()).map_err(|_| VaultError::Malformed)
    }
}

/// Parses decrypted contents in the current format.
///
/// # Errors
/// [`VaultError::Malformed`] for anything that doesn't parse or breaks a limit.
pub fn deserialise(plain: &[u8]) -> Result<Accounts, VaultError> {
    deserialise_version(plain, VERSION)
}

/// Parses decrypted contents written in format `version` (from the file's header).
///
/// # Errors
/// [`VaultError::UnsupportedVersion`], or [`VaultError::Malformed`] for anything that
/// doesn't parse or breaks a limit.
pub fn deserialise_version(plain: &[u8], version: u8) -> Result<Accounts, VaultError> {
    if !(OLDEST_VERSION..=VERSION).contains(&version) {
        return Err(VaultError::UnsupportedVersion(version));
    }
    let mut r = Reader { data: plain };
    let count = u32::from_le_bytes(r.take(4)?.try_into().map_err(|_| VaultError::Malformed)?);
    let count = usize::try_from(count).map_err(|_| VaultError::Malformed)?;
    if count > MAX_ACCOUNTS {
        return Err(VaultError::Malformed);
    }
    let mut accounts = Accounts::default();
    for _ in 0..count {
        let issuer = r.text()?;
        let account = r.text()?;
        let secret = Zeroizing::new(r.bytes(MAX_SECRET)?.to_vec());
        if account.is_empty() || secret.is_empty() {
            return Err(VaultError::Malformed);
        }
        let settings = if version == 1 {
            CodeSettings::default()
        } else {
            let &[algorithm, digits, period] = r.take(3)? else { return Err(VaultError::Malformed) };
            let algorithm = match algorithm {
                0 => Algorithm::Sha1,
                1 => Algorithm::Sha256,
                2 => Algorithm::Sha512,
                _ => return Err(VaultError::Malformed),
            };
            let settings = CodeSettings { algorithm, digits, period };
            if !settings.is_supported() {
                return Err(VaultError::Malformed);
            }
            settings
        };
        let site = if version >= 3 {
            let w = String::from_utf8(r.bytes(MAX_WEBSITE)?.to_vec()).map_err(|_| VaultError::Malformed)?;
            if !website::is_stored_form(&w) {
                return Err(VaultError::Malformed);
            }
            w
        } else {
            String::new()
        };
        // A vault never holds duplicates; refuse rather than silently merge.
        accounts
            .insert(OtpAuth { issuer, account, secret, settings }, site)
            .map_err(|_| VaultError::Malformed)?;
    }
    if !r.data.is_empty() {
        return Err(VaultError::Malformed);
    }
    Ok(accounts)
}

/// Encrypts the accounts into the vault file's bytes.
///
/// # Errors
/// [`VaultError::Random`] or [`VaultError::Malformed`] (an account breaks a limit).
pub fn seal(key: &DataKey, accounts: &Accounts) -> Result<Vec<u8>, VaultError> {
    seal_blob(key, MAGIC, &serialise(accounts)?)
}

/// Decrypts and parses a vault file's bytes.
///
/// # Errors
/// [`VaultError::NotAVault`], [`VaultError::UnsupportedVersion`], [`VaultError::Damaged`]
/// (wrong key or altered) or [`VaultError::Malformed`].
pub fn open(key: &DataKey, file: &[u8]) -> Result<Accounts, VaultError> {
    let (version, plain) = open_versioned(key, *MAGIC, file)?;
    deserialise_version(&plain, version)
}

/// Encrypts other data the app keeps under the vault's key (such as the Halite ID sign-in),
/// in the vault's file format with its own `magic`, so one kind of file can't be passed
/// off as another.
///
/// # Errors
/// [`VaultError::Random`].
pub fn seal_blob(key: &DataKey, magic: &[u8; 4], plain: &[u8]) -> Result<Vec<u8>, VaultError> {
    seal_versioned(key, *magic, VERSION, plain)
}

fn seal_versioned(key: &DataKey, magic: [u8; 4], version: u8, plain: &[u8]) -> Result<Vec<u8>, VaultError> {
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).map_err(|_| VaultError::Random)?;
    let mut header = [0u8; HEADER_LEN];
    header[..4].copy_from_slice(&magic);
    header[4] = version;
    let mut body = Zeroizing::new(plain.to_vec());
    key.aead()
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(header), &mut *body)
        .map_err(|_| VaultError::Damaged)?;
    let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + body.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

/// Decrypts what [`seal_blob`] made with the same `magic`.
///
/// # Errors
/// [`VaultError::NotAVault`] (another kind of file), [`VaultError::UnsupportedVersion`] or
/// [`VaultError::Damaged`] (wrong key or altered).
pub fn open_blob(key: &DataKey, magic: &[u8; 4], file: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    open_versioned(key, *magic, file).map(|(_, plain)| plain)
}

/// [`open_blob`], also returning the format version the file was written in.
fn open_versioned(
    key: &DataKey,
    magic: [u8; 4],
    file: &[u8],
) -> Result<(u8, Zeroizing<Vec<u8>>), VaultError> {
    if file.len() < HEADER_LEN || file[..4] != magic {
        return Err(VaultError::NotAVault);
    }
    if !(OLDEST_VERSION..=VERSION).contains(&file[4]) {
        return Err(VaultError::UnsupportedVersion(file[4]));
    }
    if file[5..HEADER_LEN] != [0, 0, 0] || file.len() < HEADER_LEN + NONCE_LEN + TAG_LEN {
        return Err(VaultError::Damaged);
    }
    let header: [u8; HEADER_LEN] = file[..HEADER_LEN].try_into().map_err(|_| VaultError::Damaged)?;
    let nonce: [u8; NONCE_LEN] =
        file[HEADER_LEN..HEADER_LEN + NONCE_LEN].try_into().map_err(|_| VaultError::Damaged)?;
    let mut body = Zeroizing::new(file[HEADER_LEN + NONCE_LEN..].to_vec());
    let len = key
        .aead()
        .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(header), &mut body)
        .map_err(|_| VaultError::Damaged)?
        .len();
    body.truncate(len);
    Ok((file[4], body))
}

/// Replaces `path` with `bytes` atomically: a temporary file in the same directory,
/// flushed to disk, then renamed over the old one (and the directory flushed), so a crash
/// leaves either the old file or the new one, never a mix.
///
/// # Errors
/// [`VaultError::Io`].
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let io = |e: std::io::Error| VaultError::Io(e.to_string());
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().ok_or_else(|| VaultError::Io("no file name".into()))?;
    // A name of its own per write, so two processes saving at once (the app and its AutoFill
    // extension) never write into the same temporary file.
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{}.{}.{n}.tmp", name.to_string_lossy(), std::process::id()));
    let written = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io(e));
    }
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// What [`Store::load`] reads back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    /// The data key as the platform sealed it.
    pub sealed_key: Vec<u8>,
    /// The vault file (see [`open`]).
    pub vault_file: Vec<u8>,
}

/// Where a vault lives: `vault.hal` (the encrypted accounts) and `vault.key` (the data key
/// as the platform sealed it) in one private directory.
#[derive(Debug, Clone)]
pub struct Store {
    dir: std::path::PathBuf,
}

impl Store {
    /// The vault files in `dir` (the app's private storage).
    #[must_use]
    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The encrypted accounts.
    #[must_use]
    pub fn vault_path(&self) -> std::path::PathBuf {
        self.dir.join("vault.hal")
    }

    /// The sealed data key.
    #[must_use]
    pub fn key_path(&self) -> std::path::PathBuf {
        self.dir.join("vault.key")
    }

    /// The Halite ID sign-in (tokens), sealed under the data key (see [`seal_blob`]). Never
    /// part of a backup: a restored vault starts signed out.
    #[must_use]
    pub fn signin_path(&self) -> std::path::PathBuf {
        self.dir.join("signin.hal")
    }

    /// Takes the vault's write lock, waiting while another process (the app or its AutoFill
    /// extension) holds it; released when the returned file is dropped. Held only around a
    /// read-modify-write, never while waiting for the person.
    ///
    /// # Errors
    /// [`VaultError::Io`].
    pub fn lock(&self) -> Result<fs::File, VaultError> {
        let io = |e: std::io::Error| VaultError::Io(e.to_string());
        create_private_dir(&self.dir)?;
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let f = options.open(self.dir.join("vault.lock")).map_err(io)?;
        f.lock().map_err(io)?;
        Ok(f)
    }

    /// The vault file's bytes now, or `None` when there's no vault.
    ///
    /// # Errors
    /// [`VaultError::Io`] when it exists but can't be read.
    pub fn read_vault_file(&self) -> Result<Option<Vec<u8>>, VaultError> {
        match fs::read(self.vault_path()) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(VaultError::Io(e.to_string())),
        }
    }

    /// Whether a vault has been set up here (both files present).
    #[must_use]
    pub fn exists(&self) -> bool {
        self.vault_path().is_file() && self.key_path().is_file()
    }

    /// The sealed key and the vault file, or `None` when there is no vault yet.
    ///
    /// # Errors
    /// [`VaultError::Io`] when the files exist but can't be read, or only one exists.
    pub fn load(&self) -> Result<Option<Stored>, VaultError> {
        let io = |e: std::io::Error| VaultError::Io(e.to_string());
        match (self.key_path().is_file(), self.vault_path().is_file()) {
            (false, false) => Ok(None),
            (true, true) => Ok(Some(Stored {
                sealed_key: fs::read(self.key_path()).map_err(io)?,
                vault_file: fs::read(self.vault_path()).map_err(io)?,
            })),
            _ => Err(VaultError::Io("one of the vault's two files is missing".into())),
        }
    }

    /// Saves the sealed key (when given: first setup or a new key) and the vault file.
    ///
    /// # Errors
    /// [`VaultError::Io`].
    pub fn save(&self, sealed_key: Option<&[u8]>, vault_file: &[u8]) -> Result<(), VaultError> {
        create_private_dir(&self.dir)?;
        if let Some(k) = sealed_key {
            write_atomic(&self.key_path(), k)?;
        }
        write_atomic(&self.vault_path(), vault_file)
    }

    fn marker(&self, name: &str) -> std::path::PathBuf {
        self.dir.join(name)
    }

    /// Whether the accounts changed since the last backup.
    #[must_use]
    pub fn backup_pending(&self) -> bool {
        self.marker(".backup-pending").is_file()
    }

    /// Whether any backup was ever made of this vault.
    #[must_use]
    pub fn backup_made(&self) -> bool {
        self.marker(".backup-made").is_file()
    }

    /// Records that the accounts changed (`true`) or are all in a backup now (`false`).
    ///
    /// # Errors
    /// [`VaultError::Io`].
    pub fn set_backup_pending(&self, pending: bool) -> Result<(), VaultError> {
        let io = |e: std::io::Error| VaultError::Io(e.to_string());
        create_private_dir(&self.dir)?;
        if pending {
            fs::write(self.marker(".backup-pending"), b"").map_err(io)
        } else {
            fs::write(self.marker(".backup-made"), b"").map_err(io)?;
            match fs::remove_file(self.marker(".backup-pending")) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(io(e)),
            }
        }
    }

    /// Deletes both files (after the user confirmed: the accounts are gone unless backed up).
    ///
    /// # Errors
    /// [`VaultError::Io`].
    pub fn delete(&self) -> Result<(), VaultError> {
        for p in [
            self.vault_path(),
            self.key_path(),
            self.signin_path(),
            self.marker(".backup-pending"),
            self.marker(".backup-made"),
        ] {
            match fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(VaultError::Io(e.to_string())),
            }
        }
        Ok(())
    }
}

fn create_private_dir(dir: &Path) -> Result<(), VaultError> {
    let io = |e: std::io::Error| VaultError::Io(e.to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        if dir.is_dir() {
            // Made by someone else first (an app preparing the folder): owner-only all the same.
            if fs::metadata(dir).map_err(io)?.permissions().mode() & 0o777 != 0o700 {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(io)?;
            }
        } else {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(io)?;
        }
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir).map_err(io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Accounts {
        let mut a = Accounts::default();
        a.add_uri("otpauth://totp/ACME:jane%40example.net?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP").unwrap();
        a.add_uri("otpauth://totp/bare?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        a.add_uri(
            "otpauth://totp/%E6%97%A5%E6%9C%AC:%E5%A4%AA%E9%83%8E?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXQ",
        )
        .unwrap();
        a.add_uri("otpauth://totp/Bank:me?secret=MFRGGZDFMZTWQ2LK&algorithm=SHA512&digits=8&period=60")
            .unwrap();
        a
    }

    /// Format 1 contents (no code settings) for one account.
    /// One account in format 2's contents: code settings, no website.
    fn format_2(issuer: &str, account: &str, secret: &[u8]) -> Vec<u8> {
        let mut plain = format_1(issuer, account, secret);
        plain.extend_from_slice(&[1, 8, 60]);
        plain
    }

    #[test]
    fn format_2_vaults_still_open_without_websites() {
        let key = DataKey::generate().unwrap();
        let file =
            seal_versioned(&key, *MAGIC, 2, &format_2("ACME", "jane", b"12345678901234567890")).unwrap();
        let a = open(&key, &file).unwrap();
        let item = &a.items()[0];
        assert_eq!(
            (item.settings.algorithm, item.settings.digits, item.settings.period),
            (Algorithm::Sha256, 8, 60)
        );
        assert_eq!(item.website, "");
        assert_eq!(file[4], 2);
        assert_eq!(seal(&key, &a).unwrap()[4], VERSION, "saving again writes the current format");
    }

    #[test]
    fn websites_survive_sealing_and_bad_ones_are_refused() {
        let key = DataKey::generate().unwrap();
        let mut a = Accounts::default();
        let id = a.add_uri("otpauth://totp/GitHub:me?secret=JBSWY3DPEHPK3PXP").unwrap();
        a.set_website(id, "github.com").unwrap();
        assert_eq!(open(&key, &seal(&key, &a).unwrap()).unwrap().items()[0].website, "github.com");

        // A file whose website isn't in stored form (upper case, a URL, too long) is refused.
        for bad in ["GitHub.com".to_owned(), "https://github.com".to_owned(), "a.".repeat(130) + "com"] {
            let mut plain = format_2("GitHub", "me", b"12345678901234567890");
            put_bytes(&mut plain, bad.as_bytes());
            let file = seal_versioned(&key, *MAGIC, 3, &plain).unwrap();
            assert_eq!(open(&key, &file).err(), Some(VaultError::Malformed), "{bad:?}");
        }
        // Format 2 contents with a stray website field: trailing bytes, refused.
        let mut plain = format_2("GitHub", "me", b"12345678901234567890");
        put_bytes(&mut plain, b"github.com");
        assert_eq!(
            open(&key, &seal_versioned(&key, *MAGIC, 2, &plain).unwrap()).err(),
            Some(VaultError::Malformed)
        );
    }

    fn format_1(issuer: &str, account: &str, secret: &[u8]) -> Vec<u8> {
        let mut plain = 1u32.to_le_bytes().to_vec();
        for b in [issuer.as_bytes(), account.as_bytes(), secret] {
            put_bytes(&mut plain, b);
        }
        plain
    }

    #[test]
    fn code_settings_survive_sealing() {
        let key = DataKey::generate().unwrap();
        let back = open(&key, &seal(&key, &sample()).unwrap()).unwrap();
        let sha512 = &back.items()[3];
        assert_eq!(sha512.settings, CodeSettings { algorithm: Algorithm::Sha512, digits: 8, period: 60 });
        assert_eq!(back.items()[0].settings, CodeSettings::default());
    }

    #[test]
    fn format_1_vaults_still_open_with_the_old_settings() {
        let key = DataKey::generate().unwrap();
        let file =
            seal_versioned(&key, *MAGIC, 1, &format_1("ACME", "jane", b"12345678901234567890")).unwrap();
        let a = open(&key, &file).unwrap();
        assert_eq!(a.items()[0].settings, CodeSettings::default());
        assert_eq!(a.items()[0].code_at(59).digits, "287082", "RFC 6238, as before");
        // Saving again writes the current format, which opens the same.
        let again = open(&key, &seal(&key, &a).unwrap()).unwrap();
        assert!(same(&a, &again, 59));
        assert_eq!(
            deserialise_version(&[], VERSION + 1).err(),
            Some(VaultError::UnsupportedVersion(VERSION + 1))
        );
    }

    #[test]
    fn settings_halite_cant_make_are_refused() {
        let mut plain = format_1("ACME", "jane", b"12345678901234567890");
        plain.extend_from_slice(&[0, 6, 30]);
        assert!(deserialise_version(&plain, 2).is_ok());
        for bad in [[3, 6, 30], [0, 7, 30], [0, 6, 15], [0, 0, 0]] {
            let n = plain.len();
            plain[n - 3..].copy_from_slice(&bad);
            assert!(matches!(deserialise_version(&plain, 2), Err(VaultError::Malformed)), "{bad:?}");
        }
        assert!(
            matches!(deserialise_version(&plain[..plain.len() - 1], 2), Err(VaultError::Malformed)),
            "cut short"
        );
    }

    fn same(a: &Accounts, b: &Accounts, at: u64) -> bool {
        a.items().len() == b.items().len()
            && a.items().iter().zip(b.items()).all(|(x, y)| {
                x.issuer == y.issuer && x.account == y.account && x.code_at(at) == y.code_at(at)
            })
    }

    #[test]
    fn seals_and_opens_with_the_same_key_only() {
        let key = DataKey::generate().unwrap();
        let file = seal(&key, &sample()).unwrap();
        assert_eq!((&file[..4], file[4]), (&b"HALV"[..], VERSION));
        let back = open(&key, &file).unwrap();
        assert!(
            same(&sample(), &back, 1_800_000_000),
            "issuers, names (including Japanese) and codes survive"
        );
        assert_eq!(back.items()[2].issuer, "日本");
        let other = DataKey::generate().unwrap();
        assert_eq!(open(&other, &file).unwrap_err(), VaultError::Damaged);
        let again = seal(&key, &sample()).unwrap();
        assert_ne!(file, again, "a fresh nonce on every save");
        assert_eq!(
            open(&key, &seal(&key, &Accounts::default()).unwrap()).unwrap().items().len(),
            0,
            "an empty vault round-trips"
        );
        let round = DataKey::from_bytes(key.as_bytes()).unwrap();
        assert!(open(&round, &file).is_ok());
        assert!(DataKey::from_bytes(&[0; 31]).is_err());
        assert_eq!(format!("{key:?}"), "DataKey(<redacted>)", "Debug never shows the key");
    }

    #[test]
    fn any_change_is_detected() {
        let key = DataKey::generate().unwrap();
        let file = seal(&key, &sample()).unwrap();
        for i in 0..file.len() {
            let mut bad = file.clone();
            bad[i] ^= 0x01;
            assert!(open(&key, &bad).is_err(), "flipping byte {i} is noticed");
        }
        assert_eq!(open(&key, &file[..file.len() - 1]).unwrap_err(), VaultError::Damaged);
        assert_eq!(open(&key, b"HALV").unwrap_err(), VaultError::NotAVault);
        assert_eq!(open(&key, b"not a vault at all").unwrap_err(), VaultError::NotAVault);
        let mut newer = file.clone();
        newer[4] = VERSION + 1;
        assert_eq!(open(&key, &newer).unwrap_err(), VaultError::UnsupportedVersion(VERSION + 1));
    }

    #[test]
    fn hostile_contents_are_refused() {
        assert_eq!(deserialise(&[]).unwrap_err(), VaultError::Malformed);
        assert_eq!(deserialise(&u32::MAX.to_le_bytes()).unwrap_err(), VaultError::Malformed, "absurd count");
        let mut one = 1u32.to_le_bytes().to_vec();
        one.extend_from_slice(&5000u16.to_le_bytes());
        assert_eq!(deserialise(&one).unwrap_err(), VaultError::Malformed, "length over the limit");
        let ok = serialise(&sample()).unwrap();
        let mut trailing = ok.to_vec();
        trailing.push(0);
        assert_eq!(deserialise(&trailing).unwrap_err(), VaultError::Malformed, "trailing bytes");
        for cut in 0..ok.len() {
            assert!(deserialise(&ok[..cut]).is_err(), "truncated at {cut}");
        }
        assert!(same(&deserialise(&ok).unwrap(), &sample(), 1_800_000_000));
    }

    #[test]
    fn writes_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.hal");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "no temporary file left: {names:?}");
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_is_owner_only_even_if_made_by_someone_else() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("made-by-the-app");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let key = DataKey::generate().unwrap();
        Store::new(&path).save(Some(b"k"), &seal(&key, &sample()).unwrap()).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn store_saves_loads_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("private"));
        assert!(!store.exists());
        assert_eq!(store.load().unwrap(), None);
        let key = DataKey::generate().unwrap();
        let file = seal(&key, &sample()).unwrap();
        store.save(Some(b"sealed-key"), &file).unwrap();
        assert!(store.exists());
        assert_eq!(
            store.load().unwrap(),
            Some(Stored { sealed_key: b"sealed-key".to_vec(), vault_file: file.clone() })
        );
        store.save(None, b"newer").unwrap();
        assert_eq!(
            store.load().unwrap().unwrap().sealed_key,
            b"sealed-key",
            "the key file is kept when not given"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(dir.path().join("private")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "the directory is private");
        }
        fs::remove_file(store.key_path()).unwrap();
        assert!(
            matches!(store.load(), Err(VaultError::Io(_))),
            "one file missing is an error, not an empty vault"
        );
        store.delete().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn blobs_open_only_with_their_key_and_kind() {
        let key = DataKey::generate().unwrap();
        let blob = seal_blob(&key, b"HALS", b"tokens").unwrap();
        assert_eq!(&**open_blob(&key, b"HALS", &blob).unwrap(), b"tokens");
        assert_eq!(open_blob(&key, MAGIC, &blob), Err(VaultError::NotAVault), "not a vault file");
        assert!(open(&key, &blob).is_err());
        assert_eq!(open_blob(&DataKey::generate().unwrap(), b"HALS", &blob), Err(VaultError::Damaged));
        let mut changed = blob.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(open_blob(&key, b"HALS", &changed), Err(VaultError::Damaged));
    }
}
