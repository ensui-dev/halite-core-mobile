package dev.ensui.halite;

import android.app.Activity;
import android.app.KeyguardManager;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.CancellationSignal;
import android.os.PersistableBundle;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyPermanentlyInvalidatedException;
import android.security.keystore.KeyProperties;
import android.security.keystore.StrongBoxUnavailableException;
import android.view.WindowManager;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.util.HashMap;
import java.util.Map;
import java.security.KeyStore;
import java.util.concurrent.Executor;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * The Android APIs the Rust app needs, kept small and in one place (halite-app-platform
 * calls these through JNI):
 *
 * - a hardware-backed AES-256-GCM key in the Android Keystore that only works after the
 *   user authenticates (fingerprint/face or the device PIN, per use) and is invalidated
 *   when new biometrics are enrolled;
 * - encrypt/decrypt with that key behind the system prompt (BiometricPrompt with a
 *   CryptoObject), results reported to Rust through {@link #nativeResult};
 * - the clipboard with the clip marked sensitive (no preview on Android 13+);
 * - FLAG_SECURE (no screenshots, no preview in Recents).
 *
 * Nothing here sees the vault's contents: it encrypts or decrypts the 32-byte data key the
 * Rust side hands it.
 */
public final class Bridge {
    private Bridge() {}

    /** The Keystore alias of the vault key. */
    public static final String KEY_ALIAS = "halite-vault-key";

    // Status codes reported to Rust (keep in sync with halite-app-platform).
    public static final int OK = 0;
    public static final int CANCELLED = 1;
    public static final int FAILED = 2;
    public static final int KEY_INVALIDATED = 3;
    public static final int NO_KEY = 4;
    public static final int NOT_SECURE = 5;

    /** Delivers a prompt's outcome to Rust: request id, status, data (or null), message. */
    private static native void nativeResult(long id, int status, byte[] data, String message);

    /**
     * Hands a camera frame's brightness plane (the first `length` bytes of `luma`) to Rust,
     * which looks for a setup QR code. True when the scan is over (a link was found and
     * delivered to Rust directly, or the scan was already ended): close the scanner.
     */
    static native boolean nativeFrame(long id, byte[] luma, int length, int width, int height, int rowStride);

    /** Ends request `id` without data (ScanActivity: cancelled or failed). */
    static void report(long id, int status, String message) {
        nativeResult(id, status, null, message);
    }

    /** Whether the device has a secure lock screen (PIN, pattern or password). */
    public static boolean deviceSecure(Activity activity) {
        KeyguardManager km = (KeyguardManager) activity.getSystemService(Context.KEYGUARD_SERVICE);
        return km != null && km.isDeviceSecure();
    }

    /**
     * What can authenticate: 0 = biometrics or the device credential are ready, 1 = no
     * secure lock screen, 2 = other (see the message in logs).
     */
    public static int authAvailability(Activity activity) {
        if (!deviceSecure(activity)) return 1;
        BiometricManager bm = activity.getSystemService(BiometricManager.class);
        int r = bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG
                | BiometricManager.Authenticators.DEVICE_CREDENTIAL);
        return r == BiometricManager.BIOMETRIC_SUCCESS ? 0 : 2;
    }

    private static KeyStore keyStore() throws Exception {
        KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        return ks;
    }

    public static boolean keyExists() throws Exception {
        return keyStore().containsAlias(KEY_ALIAS);
    }

    public static void deleteKey() throws Exception {
        keyStore().deleteEntry(KEY_ALIAS);
    }

    /**
     * Creates the vault key (replacing any old one): per-use authentication by strong
     * biometrics or the device credential (the app needs Android 11+ for exactly this),
     * StrongBox when the device has it, else the TEE. Returns whether StrongBox was used.
     */
    public static boolean createKey() throws Exception {
        try {
            generate(true);
            return true;
        } catch (StrongBoxUnavailableException e) {
            generate(false);
            return false;
        }
    }

    private static void generate(boolean strongBox) throws Exception {
        KeyGenParameterSpec.Builder b = new KeyGenParameterSpec.Builder(KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setUserAuthenticationRequired(true)
                .setInvalidatedByBiometricEnrollment(true)
                .setIsStrongBoxBacked(strongBox)
                .setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG
                        | KeyProperties.AUTH_DEVICE_CREDENTIAL);
        KeyGenerator kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        kg.init(b.build());
        kg.generateKey();
    }

    /** Encrypts behind the prompt; the result is nonce (12 bytes) followed by ciphertext+tag. */
    public static void encrypt(Activity activity, long id, byte[] plaintext, String title, String subtitle) {
        run(activity, id, Cipher.ENCRYPT_MODE, null, plaintext, title, subtitle);
    }

    /** Decrypts what {@link #encrypt} produced, behind the prompt. */
    public static void decrypt(Activity activity, long id, byte[] sealed, String title, String subtitle) {
        run(activity, id, Cipher.DECRYPT_MODE, sealed, null, title, subtitle);
    }

    private static void run(Activity activity, long id, int mode, byte[] sealed, byte[] plaintext,
                            String title, String subtitle) {
        final Cipher cipher;
        try {
            if (!deviceSecure(activity)) {
                nativeResult(id, NOT_SECURE, null, "Set a screen lock (PIN, pattern or password) first.");
                return;
            }
            SecretKey key = (SecretKey) keyStore().getKey(KEY_ALIAS, null);
            if (key == null) {
                nativeResult(id, NO_KEY, null, "The vault key is missing.");
                return;
            }
            cipher = Cipher.getInstance("AES/GCM/NoPadding");
            if (mode == Cipher.ENCRYPT_MODE) {
                cipher.init(Cipher.ENCRYPT_MODE, key);
            } else {
                if (sealed == null || sealed.length < 12 + 16) {
                    nativeResult(id, FAILED, null, "The wrapped key is damaged.");
                    return;
                }
                cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, sealed, 0, 12));
            }
        } catch (KeyPermanentlyInvalidatedException e) {
            nativeResult(id, KEY_INVALIDATED, null, "The vault key was invalidated (new biometrics were added).");
            return;
        } catch (Exception e) {
            nativeResult(id, FAILED, null, e.toString());
            return;
        }
        activity.runOnUiThread(() -> prompt(activity, id, mode, cipher, sealed, plaintext, title, subtitle));
    }

    private static void prompt(Activity activity, long id, int mode, Cipher cipher, byte[] sealed,
                               byte[] plaintext, String title, String subtitle) {
        Executor executor = activity.getMainExecutor();
        BiometricPrompt.Builder b = new BiometricPrompt.Builder(activity).setTitle(title);
        if (subtitle != null && !subtitle.isEmpty()) b.setSubtitle(subtitle);
        b.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG
                | BiometricManager.Authenticators.DEVICE_CREDENTIAL);
        BiometricPrompt.AuthenticationCallback callback = new BiometricPrompt.AuthenticationCallback() {
            @Override
            public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult result) {
                try {
                    Cipher c = result.getCryptoObject().getCipher();
                    byte[] out;
                    if (mode == Cipher.ENCRYPT_MODE) {
                        byte[] body = c.doFinal(plaintext);
                        out = ByteBuffer.allocate(12 + body.length).put(c.getIV()).put(body).array();
                    } else {
                        out = c.doFinal(sealed, 12, sealed.length - 12);
                    }
                    nativeResult(id, OK, out, null);
                } catch (Exception e) {
                    nativeResult(id, FAILED, null, e.toString());
                }
            }

            @Override
            public void onAuthenticationError(int code, CharSequence message) {
                boolean cancelled = code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED
                        || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED;
                nativeResult(id, cancelled ? CANCELLED : FAILED, null, String.valueOf(message));
            }
        };
        b.build().authenticate(new BiometricPrompt.CryptoObject(cipher), new CancellationSignal(), executor, callback);
    }

    // ---- The device key: signs deploys and rollbacks for Halite CI/CD (decision D40). ----

    /** The Keystore alias of the device key. */
    public static final String DEVICE_KEY_ALIAS = "halite-device-key";

    /** The device key's public key (SubjectPublicKeyInfo DER), or null if there is none. */
    public static byte[] deviceKeyPublic() throws Exception {
        java.security.cert.Certificate cert = keyStore().getCertificate(DEVICE_KEY_ALIAS);
        return cert == null ? null : cert.getPublicKey().getEncoded();
    }

    /**
     * Creates the device key (replacing any old one): EC P-256 for SHA256withECDSA, per-use
     * authentication by strong biometrics or the device credential, invalidated by new
     * biometrics like the vault key, StrongBox when the device has it. Returns the public key.
     */
    public static byte[] createDeviceKey() throws Exception {
        try {
            return generateDeviceKey(true);
        } catch (StrongBoxUnavailableException e) {
            return generateDeviceKey(false);
        }
    }

    private static byte[] generateDeviceKey(boolean strongBox) throws Exception {
        KeyGenParameterSpec spec = new KeyGenParameterSpec.Builder(DEVICE_KEY_ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(new java.security.spec.ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setUserAuthenticationRequired(true)
                .setInvalidatedByBiometricEnrollment(true)
                .setIsStrongBoxBacked(strongBox)
                .setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG
                        | KeyProperties.AUTH_DEVICE_CREDENTIAL)
                .build();
        java.security.KeyPairGenerator kpg =
                java.security.KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore");
        kpg.initialize(spec);
        return kpg.generateKeyPair().getPublic().getEncoded();
    }

    public static void deleteDeviceKey() throws Exception {
        keyStore().deleteEntry(DEVICE_KEY_ALIAS);
    }

    /** Signs `data` with the device key behind the prompt; reports the DER signature. */
    public static void signWithDeviceKey(Activity activity, long id, byte[] data, String title, String subtitle) {
        final java.security.Signature signature;
        try {
            if (!deviceSecure(activity)) {
                nativeResult(id, NOT_SECURE, null, "Set a screen lock (PIN, pattern or password) first.");
                return;
            }
            java.security.PrivateKey key = (java.security.PrivateKey) keyStore().getKey(DEVICE_KEY_ALIAS, null);
            if (key == null) {
                nativeResult(id, NO_KEY, null, "This phone's key is missing. Sign in again.");
                return;
            }
            signature = java.security.Signature.getInstance("SHA256withECDSA");
            signature.initSign(key);
        } catch (KeyPermanentlyInvalidatedException e) {
            nativeResult(id, KEY_INVALIDATED, null, "This phone's key was invalidated (new biometrics were added).");
            return;
        } catch (Exception e) {
            nativeResult(id, FAILED, null, e.toString());
            return;
        }
        activity.runOnUiThread(() -> {
            BiometricPrompt.Builder b = new BiometricPrompt.Builder(activity).setTitle(title);
            if (subtitle != null && !subtitle.isEmpty()) b.setSubtitle(subtitle);
            b.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG
                    | BiometricManager.Authenticators.DEVICE_CREDENTIAL);
            BiometricPrompt.AuthenticationCallback callback = new BiometricPrompt.AuthenticationCallback() {
                @Override
                public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult result) {
                    try {
                        java.security.Signature s = result.getCryptoObject().getSignature();
                        s.update(data);
                        nativeResult(id, OK, s.sign(), null);
                    } catch (Exception e) {
                        nativeResult(id, FAILED, null, e.toString());
                    }
                }

                @Override
                public void onAuthenticationError(int code, CharSequence message) {
                    boolean cancelled = code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED
                            || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED;
                    nativeResult(id, cancelled ? CANCELLED : FAILED, null, String.valueOf(message));
                }
            };
            b.build().authenticate(new BiometricPrompt.CryptoObject(signature), new CancellationSignal(),
                    activity.getMainExecutor(), callback);
        });
    }

    // ---- Files: the system's file picker (save / open) and the share sheet. ----

    /** Largest file read back from the picker (backups are small; this bounds memory). */
    private static final int MAX_READ = 16 * 1024 * 1024;

    private static final class PendingFile {
        final long id;
        final byte[] toWrite; // null when opening
        PendingFile(long id, byte[] toWrite) {
            this.id = id;
            this.toWrite = toWrite;
        }
    }

    private static final Map<Integer, PendingFile> PENDING_FILES = new HashMap<>();
    private static int nextRequest = 0x4800;

    private static synchronized int remember(long id, byte[] toWrite) {
        int request = nextRequest++;
        if (nextRequest > 0x7fff) nextRequest = 0x4800;
        PENDING_FILES.put(request, new PendingFile(id, toWrite));
        return request;
    }

    /** Asks the user where to save `bytes` (suggesting `name`); reports OK with no data. */
    public static void saveDocument(Activity activity, long id, String name, byte[] bytes) {
        int request = remember(id, bytes);
        activity.runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("application/octet-stream")
                    .putExtra(Intent.EXTRA_TITLE, name);
            activity.startActivityForResult(i, request);
        });
    }

    /** Asks the user for a file to open; reports OK with its bytes. */
    public static void openDocument(Activity activity, long id) {
        int request = remember(id, null);
        activity.runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*");
            activity.startActivityForResult(i, request);
        });
    }

    /** From HaliteActivity: finishes a save or open. */
    static void onActivityResult(Activity activity, int request, int resultCode, Intent data) {
        PendingFile p;
        synchronized (Bridge.class) {
            p = PENDING_FILES.remove(request);
        }
        if (p == null) return;
        Uri uri = data == null ? null : data.getData();
        if (resultCode != Activity.RESULT_OK || uri == null) {
            nativeResult(p.id, CANCELLED, null, "Cancelled.");
            return;
        }
        try {
            if (p.toWrite != null) {
                try (OutputStream out = activity.getContentResolver().openOutputStream(uri, "wt")) {
                    if (out == null) throw new java.io.IOException("cannot write there");
                    out.write(p.toWrite);
                }
                nativeResult(p.id, OK, new byte[0], null);
            } else {
                ByteArrayOutputStream buf = new ByteArrayOutputStream();
                try (InputStream in = activity.getContentResolver().openInputStream(uri)) {
                    if (in == null) throw new java.io.IOException("cannot read it");
                    byte[] chunk = new byte[64 * 1024];
                    int n;
                    while ((n = in.read(chunk)) > 0) {
                        if (buf.size() + n > MAX_READ) throw new java.io.IOException("the file is too large to be a backup");
                        buf.write(chunk, 0, n);
                    }
                }
                nativeResult(p.id, OK, buf.toByteArray(), null);
            }
        } catch (Exception e) {
            nativeResult(p.id, FAILED, null, e.toString());
        }
    }

    /**
     * Hands `bytes` to another app through the share sheet, as a file named `name` that
     * ShareProvider serves read-only to the chosen app. Earlier shared files are removed.
     */
    public static void shareFile(Activity activity, String name, byte[] bytes) throws Exception {
        File dir = ShareProvider.dir(activity);
        File[] old = dir.listFiles();
        if (old != null) for (File f : old) f.delete();
        if (!dir.isDirectory() && !dir.mkdirs()) throw new java.io.IOException("cannot prepare the file");
        String safe = name.replaceAll("[^A-Za-z0-9._-]", "_");
        try (FileOutputStream out = new FileOutputStream(new File(dir, safe))) {
            out.write(bytes);
        }
        Uri uri = new Uri.Builder().scheme("content").authority(ShareProvider.AUTHORITY).appendPath(safe).build();
        Intent send = new Intent(Intent.ACTION_SEND)
                .setType("application/octet-stream")
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        activity.runOnUiThread(() -> activity.startActivity(Intent.createChooser(send, "Save your Halite backup")));
    }

    /** Copies text with the clip marked sensitive (Android 13+ shows no preview). */
    public static void copySensitive(Activity activity, String text) {
        ClipboardManager cm = (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
        ClipData clip = ClipData.newPlainText("Halite code", text);
        PersistableBundle extras = new PersistableBundle();
        extras.putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true);
        clip.getDescription().setExtras(extras);
        cm.setPrimaryClip(clip);
    }

    /** The clipboard's text, or null (for the in-app Paste button). */
    public static String pasteText(Activity activity) {
        ClipboardManager cm = (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm == null || !cm.hasPrimaryClip()) return null;
        ClipData clip = cm.getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) return null;
        CharSequence text = clip.getItemAt(0).coerceToText(activity);
        return text == null ? null : text.toString();
    }

    /** Blocks screenshots and the Recents preview (FLAG_SECURE) while on. */
    public static void setSecure(Activity activity, boolean on) {
        activity.runOnUiThread(() -> {
            if (on) {
                activity.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            } else {
                activity.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
            }
        });
    }

    // ---- The QR scanner (ScanActivity); decoding happens in Rust. ----

    /** Whether there's a camera to scan with. */
    public static boolean hasCamera(Activity activity) {
        return activity.getPackageManager().hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY);
    }

    /** Opens the scanner for request `id`; the result reaches Rust from ScanActivity. */
    public static void scanQr(Activity activity, long id) {
        activity.runOnUiThread(() ->
                activity.startActivity(new Intent(activity, ScanActivity.class).putExtra(ScanActivity.EXTRA_ID, id)));
    }

    /** The request id of the sign-in waiting for the browser (0: none), and its state. */
    private static long signInId;
    private static String signInState;

    /**
     * Opens Halite ID's sign-in page in the browser. Halite ID sends the browser back to the
     * app's App Link, which SignInActivity receives and hands to Rust under request `id`,
     * if it carries this sign-in's `state`.
     */
    public static void signIn(Activity activity, long id, String url, String state) {
        synchronized (Bridge.class) {
            signInId = id;
            signInState = state;
        }
        activity.runOnUiThread(() -> {
            try {
                Intent view = new Intent(Intent.ACTION_VIEW, android.net.Uri.parse(url))
                        .addCategory(Intent.CATEGORY_BROWSABLE)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                activity.startActivity(view);
            } catch (android.content.ActivityNotFoundException e) {
                long taken = takeSignInId(state);
                if (taken != 0) report(taken, FAILED, "There's no web browser on this device to sign in with.");
            }
        });
    }

    /**
     * The waiting sign-in's id, once, if `state` is its state; else 0 and the sign-in keeps
     * waiting (a link forged by another app can't end it).
     */
    static synchronized long takeSignInId(String state) {
        if (signInId == 0 || state == null || !state.equals(signInState)) return 0;
        long id = signInId;
        signInId = 0;
        signInState = null;
        return id;
    }

    /** SignInActivity: the URL the browser came back on, for the waiting sign-in. */
    static void signInResult(long id, String url) {
        nativeResult(id, OK, url.getBytes(java.nio.charset.StandardCharsets.UTF_8), null);
    }
}
