//! Encrypted backups: the accounts, sealed with a passphrase the user chooses, in a file
//! they keep somewhere else. The way back when the vault key is gone (new biometrics, a
//! removed screen lock, a new phone).
//!
//! **Format.** `HALB` magic, a format version, then the Argon2id parameters (memory in KiB,
//! passes, lanes) and a random 16-byte salt, a random 96-bit nonce, and the
//! ChaCha20-Poly1305 ciphertext of the same contents the vault holds. Everything before the
//! ciphertext is authenticated (associated data), so the parameters can't be swapped.
//!
//! **Cost.** Argon2id with 64 MiB and 3 passes: about a second on an entry-level phone,
//! which makes guessing a passphrase expensive. Restoring refuses parameters outside sane
//! bounds, so a crafted file can't make the phone allocate gigabytes.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::accounts::Accounts;
use crate::vault;

/// The file's first bytes.
pub const MAGIC: &[u8; 4] = b"HALB";
/// The format this code writes, the vault's contents format (3: per-account websites;
/// 2: code settings). Formats 1 and 2 still restore.
pub const VERSION: u8 = 3;
/// Shortest passphrase accepted, in characters.
pub const MIN_PASSPHRASE_CHARS: usize = 12;

/// Argon2id memory, in KiB (64 MiB).
pub const M_COST: u32 = 64 * 1024;
/// Argon2id passes.
pub const T_COST: u32 = 3;
/// Argon2id lanes.
pub const P_COST: u32 = 1;

// Bounds accepted when restoring (a newer app may raise the cost, within reason).
const MAX_M_COST: u32 = 256 * 1024;
const MAX_T_COST: u32 = 10;
const MAX_P_COST: u32 = 4;

const SALT_LEN: usize = 16;
// magic 4, version 1, reserved 3, m 4, t 4, p 4, salt 16
const HEADER_LEN: usize = 4 + 1 + 3 + 4 + 4 + 4 + SALT_LEN;
const TAG_LEN: usize = 16;

/// Why a backup couldn't be made or restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupError {
    /// The passphrase is too short.
    WeakPassphrase,
    /// Not a Halite backup file.
    NotABackup,
    /// Written by a newer version of the app.
    UnsupportedVersion(u8),
    /// Wrong passphrase, or the file was damaged or altered.
    WrongPassphraseOrDamaged,
    /// The file asks for an unreasonable key-derivation cost.
    BadParameters,
    /// Decrypted, but the contents don't parse.
    Malformed,
    /// The system's random source failed.
    Random,
}

impl fmt::Display for BackupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WeakPassphrase => write!(
                f,
                "Use a passphrase of at least {MIN_PASSPHRASE_CHARS} characters (a few words work well)."
            ),
            // The sentences of vault.md §7. A wrong passphrase and a damaged file fail the same
            // check, so the passphrase sentence covers both: either way, it doesn't open.
            Self::NotABackup => f.write_str("That file isn't a Halite Vault backup."),
            Self::UnsupportedVersion(_) => f.write_str(
                "This backup was made by a newer version of Halite Vault. Update the app, then try again.",
            ),
            Self::WrongPassphraseOrDamaged => f.write_str("That passphrase doesn't open this backup."),
            Self::BadParameters | Self::Malformed => {
                f.write_str("This backup is damaged and can't be opened.")
            }
            Self::Random => f.write_str("The system's random number generator failed."),
        }
    }
}

impl std::error::Error for BackupError {}

fn derive(passphrase: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<LessSafeKey, BackupError> {
    let params = Params::new(m, t, p, Some(32)).map_err(|_| BackupError::BadParameters)?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, &mut *key)
        .map_err(|_| BackupError::BadParameters)?;
    Ok(LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &*key).map_err(|_| BackupError::BadParameters)?))
}

/// Seals the accounts into a backup file's bytes.
///
/// # Errors
/// [`BackupError::WeakPassphrase`], [`BackupError::Random`] or [`BackupError::Malformed`].
pub fn create(accounts: &Accounts, passphrase: &str) -> Result<Vec<u8>, BackupError> {
    create_with(accounts, passphrase, M_COST, T_COST, P_COST)
}

fn create_with(
    accounts: &Accounts,
    passphrase: &str,
    m: u32,
    t: u32,
    p: u32,
) -> Result<Vec<u8>, BackupError> {
    let contents = vault::serialise(accounts).map_err(|_| BackupError::Malformed)?;
    seal(contents, VERSION, passphrase, m, t, p)
}

/// Seals `contents` (in the vault's format `version`) as a backup file.
fn seal(
    contents: Zeroizing<Vec<u8>>,
    version: u8,
    passphrase: &str,
    m: u32,
    t: u32,
    p: u32,
) -> Result<Vec<u8>, BackupError> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(BackupError::WeakPassphrase);
    }
    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    rng.fill(&mut salt).map_err(|_| BackupError::Random)?;
    rng.fill(&mut nonce).map_err(|_| BackupError::Random)?;
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&[version, 0, 0, 0]);
    for v in [m, t, p] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&salt);
    let key = derive(passphrase, &salt, m, t, p)?;
    let mut body = contents;
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(&header), &mut *body)
        .map_err(|_| BackupError::Malformed)?;
    let mut out = header;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

/// [`seal`] for the compatibility vectors (`vectors.rs`): any contents, format and cost.
#[cfg(test)]
pub(crate) fn seal_for_vectors(
    contents: Zeroizing<Vec<u8>>,
    version: u8,
    passphrase: &str,
    m: u32,
    t: u32,
    p: u32,
) -> Result<Vec<u8>, BackupError> {
    seal(contents, version, passphrase, m, t, p)
}

/// A backup file's header, checked: what restoring needs before any key derivation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header<'a> {
    /// Argon2id memory, in KiB.
    pub m_cost: u32,
    /// Argon2id passes.
    pub t_cost: u32,
    /// Argon2id lanes.
    pub p_cost: u32,
    /// The salt.
    pub salt: &'a [u8],
    /// The format version.
    pub version: u8,
    /// The bytes authenticated as associated data.
    pub aad: &'a [u8],
    /// The nonce.
    pub nonce: [u8; NONCE_LEN],
    /// The ciphertext with its tag.
    pub body: &'a [u8],
}

/// Checks a backup file's header without deriving any key (cheap; also fuzzed).
///
/// # Errors
/// [`BackupError::NotABackup`], [`BackupError::UnsupportedVersion`],
/// [`BackupError::BadParameters`] or [`BackupError::WrongPassphraseOrDamaged`].
pub fn parse_header(file: &[u8]) -> Result<Header<'_>, BackupError> {
    if file.len() < 5 || &file[..4] != MAGIC {
        return Err(BackupError::NotABackup);
    }
    if !(1..=VERSION).contains(&file[4]) {
        return Err(BackupError::UnsupportedVersion(file[4]));
    }
    if file.len() < HEADER_LEN + NONCE_LEN + TAG_LEN || file[5..8] != [0, 0, 0] {
        return Err(BackupError::WrongPassphraseOrDamaged);
    }
    let word = |i: usize| u32::from_le_bytes([file[i], file[i + 1], file[i + 2], file[i + 3]]);
    let (m_cost, t_cost, p_cost) = (word(8), word(12), word(16));
    if !(Params::MIN_M_COST..=MAX_M_COST).contains(&m_cost)
        || !(1..=MAX_T_COST).contains(&t_cost)
        || !(1..=MAX_P_COST).contains(&p_cost)
    {
        return Err(BackupError::BadParameters);
    }
    let nonce: [u8; NONCE_LEN] = file[HEADER_LEN..HEADER_LEN + NONCE_LEN]
        .try_into()
        .map_err(|_| BackupError::WrongPassphraseOrDamaged)?;
    Ok(Header {
        version: file[4],
        m_cost,
        t_cost,
        p_cost,
        salt: &file[HEADER_LEN - SALT_LEN..HEADER_LEN],
        aad: &file[..HEADER_LEN],
        nonce,
        body: &file[HEADER_LEN + NONCE_LEN..],
    })
}

/// Opens a backup file with its passphrase.
///
/// # Errors
/// [`BackupError`] saying what's wrong.
pub fn restore(file: &[u8], passphrase: &str) -> Result<Accounts, BackupError> {
    let h = parse_header(file)?;
    let key = derive(passphrase, h.salt, h.m_cost, h.t_cost, h.p_cost)?;
    let mut body = Zeroizing::new(h.body.to_vec());
    let plain = key
        .open_in_place(Nonce::assume_unique_for_key(h.nonce), Aad::from(h.aad), &mut body)
        .map_err(|_| BackupError::WrongPassphraseOrDamaged)?;
    vault::deserialise_version(plain, h.version).map_err(|_| BackupError::Malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_the_specs_sentences() {
        // vault.md §7, shown as written by both apps.
        assert_eq!(BackupError::NotABackup.to_string(), "That file isn't a Halite Vault backup.");
        assert_eq!(
            BackupError::WrongPassphraseOrDamaged.to_string(),
            "That passphrase doesn't open this backup."
        );
        assert_eq!(BackupError::Malformed.to_string(), "This backup is damaged and can't be opened.");
        assert_eq!(BackupError::BadParameters.to_string(), BackupError::Malformed.to_string());
        assert_eq!(
            crate::accounts::AddError::Duplicate.to_string(),
            "This account is already in Halite Vault."
        );
    }

    const PASS: &str = "correct horse battery";

    fn sample() -> Accounts {
        let mut a = Accounts::default();
        a.add_uri("otpauth://totp/ACME:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP").unwrap();
        a.add_uri("otpauth://totp/Forgejo:jane?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        a
    }

    // Cheap parameters for the tests that don't measure the real cost.
    fn quick(accounts: &Accounts, pass: &str) -> Result<Vec<u8>, BackupError> {
        create_with(accounts, pass, Params::MIN_M_COST, 1, 1)
    }

    #[test]
    fn format_2_backups_still_restore_and_websites_round_trip() {
        // A backup made before websites: code settings, no website.
        let mut plain = 1u32.to_le_bytes().to_vec();
        for b in [&b"ACME"[..], b"jane", b"12345678901234567890"] {
            plain.extend_from_slice(&u16::try_from(b.len()).unwrap().to_le_bytes());
            plain.extend_from_slice(b);
        }
        plain.extend_from_slice(&[0, 6, 30]);
        let file = seal(Zeroizing::new(plain), 2, PASS, Params::MIN_M_COST, 1, 1).unwrap();
        let a = restore(&file, PASS).unwrap();
        assert_eq!((a.items()[0].website.as_str(), a.items()[0].code_at(59).digits.as_str()), ("", "287082"));

        let mut b = sample();
        let id = b.items()[0].id;
        b.set_website(id, "acme.example").unwrap();
        let file = quick(&b, PASS).unwrap();
        assert_eq!(parse_header(&file).unwrap().version, 3);
        assert_eq!(restore(&file, PASS).unwrap().items()[0].website, "acme.example");
    }

    #[test]
    fn format_1_backups_still_restore() {
        // A backup made before code settings: issuer, account, secret only.
        let mut plain = 1u32.to_le_bytes().to_vec();
        for b in [&b"ACME"[..], b"jane", b"12345678901234567890"] {
            plain.extend_from_slice(&u16::try_from(b.len()).unwrap().to_le_bytes());
            plain.extend_from_slice(b);
        }
        let file = seal(Zeroizing::new(plain), 1, PASS, Params::MIN_M_COST, 1, 1).unwrap();
        assert_eq!(parse_header(&file).unwrap().version, 1);
        let a = restore(&file, PASS).unwrap();
        assert_eq!(a.items()[0].settings, crate::otpauth::CodeSettings::default());
        assert_eq!(a.items()[0].code_at(59).digits, "287082");
    }

    #[test]
    fn code_settings_survive_a_backup() {
        let mut accounts = sample();
        accounts
            .add_uri("otpauth://totp/Bank:me?secret=MFRGGZDFMZTWQ2LK&algorithm=SHA256&digits=8&period=60")
            .unwrap();
        let file = quick(&accounts, PASS).unwrap();
        assert_eq!(parse_header(&file).unwrap().version, VERSION);
        let back = restore(&file, PASS).unwrap();
        assert_eq!(back.items()[2].settings, accounts.items()[2].settings);
        assert_eq!(back.items()[2].code_at(1_800_000_000), accounts.items()[2].code_at(1_800_000_000));
    }

    #[test]
    fn restores_with_the_right_passphrase_only() {
        let file = quick(&sample(), PASS).unwrap();
        assert_eq!((&file[..4], file[4]), (&b"HALB"[..], VERSION));
        let back = restore(&file, PASS).unwrap();
        assert_eq!(back.items().len(), 2);
        assert_eq!(back.items()[1].code_at(1_800_000_000), sample().items()[1].code_at(1_800_000_000));
        assert_eq!(
            restore(&file, "correct horse batterY").unwrap_err(),
            BackupError::WrongPassphraseOrDamaged
        );
        assert_ne!(quick(&sample(), PASS).unwrap(), file, "fresh salt and nonce each time");
        assert_eq!(quick(&sample(), "short").unwrap_err(), BackupError::WeakPassphrase);
        assert_eq!(
            quick(&sample(), "日本語のパスフレーズです").map(|_| ()),
            Ok(()),
            "length counts characters, not bytes"
        );
    }

    #[test]
    fn the_real_cost_round_trips() {
        let file = create(&sample(), PASS).unwrap();
        assert_eq!(restore(&file, PASS).unwrap().items().len(), 2);
        assert_eq!(u32::from_le_bytes(file[8..12].try_into().unwrap()), M_COST);
    }

    #[test]
    fn tampering_and_hostile_files_are_refused() {
        let file = quick(&sample(), PASS).unwrap();
        // Any changed byte: the header is authenticated, the body too. (Parameter bytes that
        // stay valid still change the derived key, so the result is a refusal either way.)
        for i in 0..file.len() {
            let mut bad = file.clone();
            bad[i] ^= 0x01;
            assert!(restore(&bad, PASS).is_err(), "flipping byte {i} is noticed");
        }
        let mut greedy = file.clone();
        greedy[8..12].copy_from_slice(&(4 * 1024 * 1024u32).to_le_bytes()); // 4 GiB
        assert_eq!(restore(&greedy, PASS).unwrap_err(), BackupError::BadParameters);
        let mut slow = file.clone();
        slow[12..16].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(restore(&slow, PASS).unwrap_err(), BackupError::BadParameters);
        assert_eq!(restore(b"HALV\x01vault, not backup", PASS).unwrap_err(), BackupError::NotABackup);
        let mut newer = file;
        newer[4] = 9;
        assert_eq!(restore(&newer, PASS).unwrap_err(), BackupError::UnsupportedVersion(9));
        assert_eq!(restore(b"HALB\x01", PASS).unwrap_err(), BackupError::WrongPassphraseOrDamaged);
    }
}
