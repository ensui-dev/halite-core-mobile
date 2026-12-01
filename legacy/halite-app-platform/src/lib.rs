//! The Halite app's platform layer: everything that needs the operating system, behind
//! one small API the rest of the app (and its tests) can use without knowing the platform.
//!
//! - **The vault key's protector**: a hardware-backed key (Android Keystore) that only
//!   works after the user authenticates with fingerprint/face or the device PIN, per use.
//!   [`Platform::seal`] and [`Platform::open`] encrypt and decrypt a small secret (the
//!   vault's data key) with it, behind the system prompt. The result arrives later, on
//!   another thread, through the callback.
//! - **The clipboard**, with the clip marked sensitive ([`Platform::copy_sensitive`]).
//! - **Screenshot blocking** ([`Platform::set_secure`]).
//!
//! On Android this calls `dev.ensui.halite.Bridge` (Java, in `android/`) through JNI. On
//! the desktop there is no keystore: [`Platform::desktop`] is for development and tests
//! only and protects nothing.

use std::fmt;

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;

/// Why a prompt-protected operation didn't produce a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// The user dismissed the prompt.
    Cancelled,
    /// The key was invalidated (new biometrics were enrolled): restore from the backup.
    KeyInvalidated,
    /// There is no vault key yet.
    NoKey,
    /// The device has no secure lock screen (PIN, pattern or password).
    NotSecure,
    /// Anything else, with the platform's message.
    Failed(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Cancelled."),
            Self::KeyInvalidated => f.write_str("New fingerprints or faces were added to this device, so the vault key no longer works. Restore your backup."),
            Self::NoKey => f.write_str("The vault key is missing."),
            Self::NotSecure => f.write_str("Set a screen lock (PIN, pattern or password) first."),
            Self::Failed(m) => write!(f, "Unlocking failed: {m}"),
        }
    }
}

impl std::error::Error for AuthError {}

/// A platform call that failed outright (not a prompt outcome).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// Whether the device can authenticate the user for the vault key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// Biometrics or the device credential are ready.
    Ready,
    /// No secure lock screen: the user must set a PIN, pattern or password.
    NoScreenLock,
    /// Something else prevents it (the platform logs why).
    Unavailable,
}

/// The text of the system prompt.
#[derive(Debug, Clone, Copy)]
pub struct Prompt<'a> {
    /// Title, e.g. "Unlock Halite".
    pub title: &'a str,
    /// Optional second line.
    pub subtitle: &'a str,
}

/// Receives a prompt's outcome: the output bytes, or why there are none. Called once, on
/// a platform thread (Android: the UI thread), so hand it to your event loop.
pub type Done = Box<dyn FnOnce(Result<Vec<u8>, AuthError>) + Send + 'static>;

/// The platform.
pub struct Platform {
    #[cfg(target_os = "android")]
    inner: android::Android,
    #[cfg(not(target_os = "android"))]
    inner: desktop::Desktop,
}

impl Platform {
    /// The Android platform, for the running activity.
    ///
    /// # Errors
    /// When the Java bridge can't be found or registered (a broken build).
    #[cfg(target_os = "android")]
    pub fn android(app: &android_activity::AndroidApp) -> Result<Self, Error> {
        Ok(Self { inner: android::Android::new(app)? })
    }

    /// The desktop stand-in, for development and tests: the clipboard works, the
    /// "keystore" protects nothing and the prompt always succeeds at once.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    pub fn desktop() -> Self {
        Self { inner: desktop::Desktop::default() }
    }

    /// The desktop stand-in with a "browser": `browser` gets the sign-in URL and returns
    /// the URL the browser would come back on (e.g. from the fake Halite ID), or why not.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    pub fn with_browser(
        mut self,
        browser: impl Fn(&str) -> Result<String, String> + Send + Sync + 'static,
    ) -> Self {
        self.inner.browser = Some(Box::new(browser));
        self
    }

    /// The desktop stand-in, keeping its unprotected key in `file` so a development vault
    /// can be reopened after a restart. Development only.
    #[cfg(not(target_os = "android"))]
    #[must_use]
    pub fn desktop_persistent(file: std::path::PathBuf) -> Self {
        Self { inner: desktop::Desktop::persistent(file) }
    }

    /// Copies text to the clipboard, marked sensitive where the platform supports it.
    ///
    /// # Errors
    /// The platform's error.
    pub fn copy_sensitive(&self, text: &str) -> Result<(), Error> {
        self.inner.copy_sensitive(text)
    }

    /// The clipboard's text, if it holds any (for the in-app Paste button).
    ///
    /// # Errors
    /// The platform's error.
    pub fn paste_text(&self) -> Result<Option<String>, Error> {
        self.inner.paste_text()
    }

    /// Asks the user where to save `bytes` (the system's file picker, suggesting `name`);
    /// `done` gets an empty `Ok` once written, or why not (Cancelled when they backed out).
    pub fn save_document(&self, name: &str, bytes: &[u8], done: Done) {
        self.inner.save_document(name, bytes, done);
    }

    /// Asks the user for a file to open (the system's file picker); `done` gets its bytes.
    pub fn open_document(&self, done: Done) {
        self.inner.open_document(done);
    }

    /// Hands `bytes` to another app through the share sheet, as a file named `name`.
    ///
    /// # Errors
    /// The platform's error.
    pub fn share_file(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        self.inner.share_file(name, bytes)
    }

    /// Whether the device has a camera to scan QR codes with.
    #[must_use]
    pub fn has_camera(&self) -> bool {
        self.inner.has_camera()
    }

    /// Opens the camera to scan a setup QR code. Frames are decoded in Rust as they arrive;
    /// `done` gets the first `otpauth://` link's bytes (wrap them in `Zeroizing`: they hold
    /// the secret), or Cancelled when the user backs out, or why the camera couldn't run.
    pub fn scan_qr(&self, done: Done) {
        self.inner.scan_qr(done);
    }

    /// The device key's public key (SubjectPublicKeyInfo DER, P-256), if this phone has one.
    /// The device key signs deploys and rollbacks; using it needs the fingerprint, face or
    /// PIN every time.
    ///
    /// # Errors
    /// The platform's error.
    pub fn device_key(&self) -> Result<Option<Vec<u8>>, Error> {
        self.inner.device_key()
    }

    /// Makes a new device key (replacing any old one) and returns its public key.
    ///
    /// # Errors
    /// The platform's error.
    pub fn create_device_key(&self) -> Result<Vec<u8>, Error> {
        self.inner.create_device_key()
    }

    /// Deletes the device key (signing out).
    ///
    /// # Errors
    /// The platform's error.
    pub fn delete_device_key(&self) -> Result<(), Error> {
        self.inner.delete_device_key()
    }

    /// Signs `data` with the device key behind the system prompt (ECDSA P-256 with SHA-256,
    /// DER); `done` gets the signature, or why not.
    pub fn sign_with_device_key(&self, data: &[u8], prompt: Prompt<'_>, done: Done) {
        self.inner.sign_with_device_key(data, prompt, done);
    }

    /// Opens `url` (Halite ID's sign-in page) in the browser. When Halite ID sends the
    /// browser back to the app's redirect URI (an App Link) with this sign-in's `state`,
    /// `done` gets that URL's bytes; a link with another state (e.g. forged by another app)
    /// is ignored and the sign-in keeps waiting. Cancelled after
    /// [`Platform::cancel_sign_in`]. One sign-in at a time: a new one ends the previous one
    /// as cancelled.
    pub fn sign_in(&self, url: &str, state: &str, done: Done) {
        self.inner.sign_in(url, state, done);
    }

    /// Gives up on the sign-in waiting for the browser (its `done` gets Cancelled); a late
    /// answer from the browser is then ignored.
    pub fn cancel_sign_in(&self) {
        self.inner.cancel_sign_in();
    }

    /// Blocks (or allows) screenshots and the app's preview in the recent-apps view.
    ///
    /// # Errors
    /// The platform's error.
    pub fn set_secure(&self, on: bool) -> Result<(), Error> {
        self.inner.set_secure(on)
    }

    /// Whether the user can authenticate for the vault key.
    ///
    /// # Errors
    /// The platform's error.
    pub fn availability(&self) -> Result<Availability, Error> {
        self.inner.availability()
    }

    /// Whether the vault key exists.
    ///
    /// # Errors
    /// The platform's error.
    pub fn key_exists(&self) -> Result<bool, Error> {
        self.inner.key_exists()
    }

    /// Creates the vault key, replacing any old one (old sealed data becomes unreadable). On
    /// Android it needs the user's strong biometrics or device PIN for every use (the app
    /// requires Android 11+ for that).
    /// Returns whether it lives in a dedicated security chip (StrongBox) rather than the
    /// processor's trusted environment.
    ///
    /// # Errors
    /// The platform's error (e.g. no secure lock screen).
    pub fn create_key(&self) -> Result<bool, Error> {
        self.inner.create_key()
    }

    /// Deletes the vault key (sealed data becomes unreadable).
    ///
    /// # Errors
    /// The platform's error.
    pub fn delete_key(&self) -> Result<(), Error> {
        self.inner.delete_key()
    }

    /// Encrypts `plaintext` with the vault key after the user authenticates; `done`
    /// receives the sealed bytes.
    pub fn seal(&self, plaintext: &[u8], prompt: Prompt<'_>, done: Done) {
        self.inner.seal(plaintext, prompt, done);
    }

    /// Decrypts what [`Platform::seal`] produced after the user authenticates; `done`
    /// receives the plaintext.
    pub fn open(&self, sealed: &[u8], prompt: Prompt<'_>, done: Done) {
        self.inner.open(sealed, prompt, done);
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const PROMPT: Prompt<'static> = Prompt { title: "Unlock Halite", subtitle: "" };

    fn wait(f: impl FnOnce(Done)) -> Result<Vec<u8>, AuthError> {
        let (tx, rx) = mpsc::channel();
        f(Box::new(move |r| tx.send(r).unwrap()));
        rx.recv().unwrap()
    }

    #[test]
    fn desktop_stand_in_round_trips_and_reports_missing_keys() {
        let p = Platform::desktop();
        assert_eq!(p.availability(), Ok(Availability::Ready));
        assert_eq!(p.key_exists(), Ok(false));
        assert_eq!(wait(|d| p.seal(b"data key", PROMPT, d)), Err(AuthError::NoKey));
        assert_eq!(p.create_key(), Ok(false));
        let sealed = wait(|d| p.seal(b"data key", PROMPT, d)).unwrap();
        assert_ne!(sealed, b"data key", "sealed bytes aren't the plaintext");
        assert_eq!(wait(|d| p.open(&sealed, PROMPT, d)), Ok(b"data key".to_vec()));
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(matches!(wait(|d| p.open(&tampered, PROMPT, d)), Err(AuthError::Failed(_))));
        p.create_key().unwrap();
        assert!(
            matches!(wait(|d| p.open(&sealed, PROMPT, d)), Err(AuthError::Failed(_))),
            "a new key can't open the old data"
        );
        p.delete_key().unwrap();
        assert_eq!(p.key_exists(), Ok(false));
        assert_eq!(p.set_secure(true), Ok(()));
    }
}
