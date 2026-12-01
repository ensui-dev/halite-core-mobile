//! The desktop stand-in (development and tests). There is no keystore on the desktop: the
//! "key" is a number in memory and "sealing" only scrambles and checksums, so tests can
//! see tampering and key replacement behave like on a phone. It protects nothing; the
//! app never stores real secrets this way.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};

use crate::{AuthError, Availability, Done, Error, Prompt};

/// A P-256 public point as SubjectPublicKeyInfo DER (what Android's `getEncoded` gives).
fn spki(point: &[u8]) -> Vec<u8> {
    const HEADER: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86,
        0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let mut out = HEADER.to_vec();
    out.extend_from_slice(point);
    out
}

/// The desktop "browser": the sign-in URL in, the redirect URL out.
pub type Browser = Box<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

#[derive(Default)]
pub struct Desktop {
    /// The stand-in device key (PKCS#8), if made. Unprotected: development only.
    device_key: Mutex<Option<Vec<u8>>>,
    key: Mutex<Option<u64>>,
    /// Where the stand-in keeps its key between runs (development only; unprotected).
    file: Option<std::path::PathBuf>,
    /// Answers sign-ins at once (the fake Halite ID), if set.
    pub browser: Option<Browser>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

fn mix(mut x: u64) -> u64 {
    // splitmix64: a fixed scramble, not cryptography.
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn scramble(key: u64, data: &[u8]) -> Vec<u8> {
    data.iter().enumerate().map(|(i, b)| b ^ mix(key ^ i as u64).to_le_bytes()[i % 8]).collect()
}

fn checksum(key: u64, data: &[u8]) -> u64 {
    data.iter().fold(mix(key), |h, b| mix(h ^ u64::from(*b)))
}

impl Desktop {
    /// A stand-in that keeps its (unprotected) key in `file`, so a development vault can be
    /// reopened after a restart.
    pub fn persistent(file: std::path::PathBuf) -> Self {
        let key = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse().ok());
        let device_key = std::fs::read(file.with_extension("device-key")).ok();
        Self { key: Mutex::new(key), device_key: Mutex::new(device_key), file: Some(file), browser: None }
    }

    #[allow(clippy::unused_self)] // Same shape as on Android.
    pub fn copy_sensitive(&self, text: &str) -> Result<(), Error> {
        let mut cb = arboard::Clipboard::new().map_err(|e| Error(e.to_string()))?;
        cb.set_text(text).map_err(|e| Error(e.to_string()))
    }

    /// Where the stand-in saves and finds "documents": next to its key file, else a temp dir.
    fn files_dir(&self) -> std::path::PathBuf {
        self.file
            .as_ref()
            .and_then(|f| f.parent())
            .map_or_else(std::env::temp_dir, std::path::Path::to_path_buf)
            .join("backups")
    }

    #[allow(clippy::unused_self)] // Same shape as on Android.
    pub fn has_camera(&self) -> bool {
        false
    }

    #[allow(clippy::unused_self)] // Same shape as on Android.
    pub fn scan_qr(&self, done: Done) {
        done(Err(AuthError::Failed("there is no camera on the desktop".into())));
    }

    fn device_pair(pkcs8: &[u8]) -> Result<EcdsaKeyPair, Error> {
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8, &SystemRandom::new())
            .map_err(|e| Error(e.to_string()))
    }

    pub fn device_key(&self) -> Result<Option<Vec<u8>>, Error> {
        let pkcs8 = self.device_key.lock().map_err(|e| Error(e.to_string()))?.clone();
        pkcs8.map(|p| Ok(spki(Self::device_pair(&p)?.public_key().as_ref()))).transpose()
    }

    pub fn create_device_key(&self) -> Result<Vec<u8>, Error> {
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
            .map_err(|e| Error(e.to_string()))?
            .as_ref()
            .to_vec();
        if let Some(f) = &self.file {
            std::fs::write(f.with_extension("device-key"), &pkcs8).map_err(|e| Error(e.to_string()))?;
        }
        let public = spki(Self::device_pair(&pkcs8)?.public_key().as_ref());
        *self.device_key.lock().map_err(|e| Error(e.to_string()))? = Some(pkcs8);
        Ok(public)
    }

    pub fn delete_device_key(&self) -> Result<(), Error> {
        *self.device_key.lock().map_err(|e| Error(e.to_string()))? = None;
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f.with_extension("device-key"));
        }
        Ok(())
    }

    pub fn sign_with_device_key(&self, data: &[u8], _prompt: Prompt<'_>, done: Done) {
        let pkcs8 = self.device_key.lock().ok().and_then(|k| k.clone());
        done(match pkcs8 {
            None => Err(AuthError::NoKey),
            Some(p) => Self::device_pair(&p).map_err(|e| AuthError::Failed(e.0)).and_then(|pair| {
                pair.sign(&SystemRandom::new(), data)
                    .map(|s| s.as_ref().to_vec())
                    .map_err(|e| AuthError::Failed(e.to_string()))
            }),
        });
    }

    pub fn sign_in(&self, url: &str, _state: &str, done: Done) {
        done(match &self.browser {
            Some(browser) => browser(url).map(String::into_bytes).map_err(AuthError::Failed),
            None => Err(AuthError::Failed("there is no browser in the desktop stand-in".into())),
        });
    }

    #[allow(clippy::unused_self)] // Same shape as on Android; desktop sign-ins end at once.
    pub fn cancel_sign_in(&self) {}

    pub fn save_document(&self, name: &str, bytes: &[u8], done: Done) {
        let dir = self.files_dir();
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '_' })
            .collect();
        let result = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(safe), bytes));
        done(result.map(|()| Vec::new()).map_err(|e| AuthError::Failed(e.to_string())));
    }

    pub fn open_document(&self, done: Done) {
        // The newest file in the stand-in's folder.
        let newest = std::fs::read_dir(self.files_dir())
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .max_by_key(|(t, _)| *t)
            .map(|(_, p)| p);
        done(match newest {
            Some(p) => std::fs::read(p).map_err(|e| AuthError::Failed(e.to_string())),
            None => Err(AuthError::Cancelled),
        });
    }

    pub fn share_file(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let dir = self.files_dir();
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '_' })
            .collect();
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join(safe), bytes))
            .map_err(|e| Error(e.to_string()))
    }

    #[allow(clippy::unused_self)] // Same shape as on Android.
    pub fn paste_text(&self) -> Result<Option<String>, Error> {
        let mut cb = arboard::Clipboard::new().map_err(|e| Error(e.to_string()))?;
        Ok(cb.get_text().ok().filter(|t| !t.is_empty()))
    }

    #[allow(clippy::unused_self, clippy::unnecessary_wraps)] // Same shape as on Android.
    pub fn set_secure(&self, _on: bool) -> Result<(), Error> {
        Ok(())
    }

    #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
    pub fn availability(&self) -> Result<Availability, Error> {
        Ok(Availability::Ready)
    }

    pub fn key_exists(&self) -> Result<bool, Error> {
        Ok(self.key.lock().map_err(|e| Error(e.to_string()))?.is_some())
    }

    pub fn create_key(&self) -> Result<bool, Error> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        #[allow(clippy::cast_possible_truncation)] // Only the low bits matter here.
        let key = mix(nanos as u64 ^ NEXT.fetch_add(1, Ordering::Relaxed));
        *self.key.lock().map_err(|e| Error(e.to_string()))? = Some(key);
        if let Some(f) = &self.file {
            std::fs::write(f, key.to_string()).map_err(|e| Error(e.to_string()))?;
        }
        Ok(false)
    }

    pub fn delete_key(&self) -> Result<(), Error> {
        *self.key.lock().map_err(|e| Error(e.to_string()))? = None;
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f);
        }
        Ok(())
    }

    fn current(&self) -> Result<u64, AuthError> {
        self.key.lock().map_err(|e| AuthError::Failed(e.to_string()))?.ok_or(AuthError::NoKey)
    }

    pub fn seal(&self, plaintext: &[u8], _prompt: Prompt<'_>, done: Done) {
        done(self.current().map(|key| {
            let mut out = scramble(key, plaintext);
            out.extend_from_slice(&checksum(key, plaintext).to_le_bytes());
            out
        }));
    }

    pub fn open(&self, sealed: &[u8], _prompt: Prompt<'_>, done: Done) {
        done(self.current().and_then(|key| {
            let Some(split) = sealed.len().checked_sub(8) else {
                return Err(AuthError::Failed("the sealed data is damaged".into()));
            };
            let plain = scramble(key, &sealed[..split]);
            if sealed[split..] == checksum(key, &plain).to_le_bytes() {
                Ok(plain)
            } else {
                Err(AuthError::Failed("the sealed data is damaged or was sealed with another key".into()))
            }
        }));
    }
}
