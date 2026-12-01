//! Android: calls `dev.ensui.halite.Bridge` (Java) through JNI.
//!
//! Prompt outcomes come back asynchronously: the Java side calls the registered native
//! method `Bridge.nativeResult(id, status, data, message)` on the UI thread, which finds
//! the waiting [`Done`] by its request id.
//!
//! The only unsafe code is here: turning the VM and activity pointers android-activity
//! hands us into JNI handles, and the native method's entry point (`extern "system"`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong};
use jni::{JNIEnv, JavaVM, NativeMethod};

use crate::{AuthError, Availability, Done, Error, Prompt};

const BRIDGE: &str = "dev.ensui.halite.Bridge";

// Status codes from Bridge.java.
const OK: jint = 0;
const CANCELLED: jint = 1;
const KEY_INVALIDATED: jint = 3;
const NO_KEY: jint = 4;
const NOT_SECURE: jint = 5;

/// Waiting prompt callbacks, by request id.
fn pending() -> &'static Mutex<HashMap<i64, Done>> {
    static PENDING: OnceLock<Mutex<HashMap<i64, Done>>> = OnceLock::new();
    PENDING.get_or_init(Mutex::default)
}

static NEXT_ID: AtomicI64 = AtomicI64::new(1);

pub struct Android {
    vm: JavaVM,
    activity: GlobalRef,
    bridge: GlobalRef,
    /// The request id of the sign-in waiting for the browser, if any.
    sign_in: Mutex<Option<i64>>,
}

fn jerr(env: &mut JNIEnv<'_>, e: &jni::errors::Error) -> Error {
    // A Java exception: describe it to logcat, clear it, and report its text.
    if env.exception_check().unwrap_or(false) {
        let text = env
            .exception_occurred()
            .ok()
            .and_then(|t| {
                env.exception_clear().ok()?;
                let s = env.call_method(&t, "toString", "()Ljava/lang/String;", &[]).ok()?.l().ok()?;
                env.get_string(&JString::from(s)).ok().map(String::from)
            })
            .unwrap_or_else(|| e.to_string());
        let _ = env.exception_clear();
        return Error(text);
    }
    Error(e.to_string())
}

/// `Bridge.nativeFrame(long id, byte[] luma, int length, int width, int height, int rowStride)`:
/// a camera frame's brightness plane, from `ScanActivity`'s camera thread. Decodes it and,
/// on an `otpauth://` link, hands the link to the scan's [`Done`] and returns true (the
/// scanner closes). The link never goes back to Java.
extern "system" fn native_frame<'local>(
    env: JNIEnv<'local>,
    _class: JClass<'local>,
    id: jlong,
    luma: JByteArray<'local>,
    length: jint,
    width: jint,
    height: jint,
    row_stride: jint,
) -> jboolean {
    // The scan already ended (cancelled, or a frame already matched): close the scanner.
    if !pending().lock().is_ok_and(|p| p.contains_key(&id)) {
        return JNI_TRUE;
    }
    let (Ok(length), Ok(width), Ok(height), Ok(row_stride)) = (
        usize::try_from(length),
        usize::try_from(width),
        usize::try_from(height),
        usize::try_from(row_stride),
    ) else {
        return JNI_FALSE;
    };
    // The frame may show the secret: wipe the copy when done.
    let Ok(mut pixels) = env.convert_byte_array(&luma).map(zeroize::Zeroizing::new) else { return JNI_FALSE };
    pixels.truncate(length);
    let frame = halite_app_core::qr::Frame { width, height, row_stride, luma: &pixels };
    let Some(link) = halite_app_core::qr::find_otpauth(&frame) else { return JNI_FALSE };
    if let Some(done) = pending().lock().ok().and_then(|mut p| p.remove(&id)) {
        done(Ok(link.as_bytes().to_vec()));
    }
    JNI_TRUE
}

/// `Bridge.nativeResult(long id, int status, byte[] data, String message)`.
extern "system" fn native_result<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    id: jlong,
    status: jint,
    data: JByteArray<'local>,
    message: JString<'local>,
) {
    let Some(done) = pending().lock().ok().and_then(|mut p| p.remove(&id)) else { return };
    let text = if message.is_null() {
        String::new()
    } else {
        env.get_string(&message).map_or_else(|_| String::new(), String::from)
    };
    let result = match status {
        OK if !data.is_null() => env.convert_byte_array(&data).map_err(|e| AuthError::Failed(e.to_string())),
        CANCELLED => Err(AuthError::Cancelled),
        KEY_INVALIDATED => Err(AuthError::KeyInvalidated),
        NO_KEY => Err(AuthError::NoKey),
        NOT_SECURE => Err(AuthError::NotSecure),
        _ => Err(AuthError::Failed(text)),
    };
    done(result);
}

impl Android {
    pub fn new(app: &android_activity::AndroidApp) -> Result<Self, Error> {
        // SAFETY: android-activity guarantees both pointers stay valid while the app runs.
        #[allow(unsafe_code)]
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| Error(e.to_string()))?;
        #[allow(unsafe_code)]
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let mut env = vm.attach_current_thread().map_err(|e| Error(e.to_string()))?;
        let result = (|| -> jni::errors::Result<(GlobalRef, GlobalRef)> {
            // Native threads see only the system class loader; load our class through the app's.
            let loader =
                env.call_method(&activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
            let name = env.new_string(BRIDGE)?;
            let class = env
                .call_method(
                    &loader,
                    "loadClass",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            let class = JClass::from(class);
            env.register_native_methods(
                &class,
                &[
                    NativeMethod {
                        name: "nativeResult".into(),
                        sig: "(JI[BLjava/lang/String;)V".into(),
                        fn_ptr: native_result as *mut c_void,
                    },
                    NativeMethod {
                        name: "nativeFrame".into(),
                        sig: "(J[BIIII)Z".into(),
                        fn_ptr: native_frame as *mut c_void,
                    },
                ],
            )?;
            Ok((env.new_global_ref(&activity)?, env.new_global_ref(&class)?))
        })();
        let (activity, bridge) = result.map_err(|e| jerr(&mut env, &e))?;
        drop(env);
        Ok(Self { vm, activity, bridge, sign_in: Mutex::new(None) })
    }

    fn with_env<T>(
        &self,
        f: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>) -> jni::errors::Result<T>,
    ) -> Result<T, Error> {
        let mut env = self.vm.attach_current_thread().map_err(|e| Error(e.to_string()))?;
        let class: &JClass<'_> = self.bridge.as_obj().into();
        let result = f(&mut env, class, self.activity.as_obj());
        result.map_err(|e| jerr(&mut env, &e))
    }

    pub fn copy_sensitive(&self, text: &str) -> Result<(), Error> {
        self.with_env(|env, class, activity| {
            let text = env.new_string(text)?;
            env.call_static_method(
                class,
                "copySensitive",
                "(Landroid/app/Activity;Ljava/lang/String;)V",
                &[JValue::Object(activity), JValue::Object(&text)],
            )?;
            Ok(())
        })
    }

    pub fn paste_text(&self) -> Result<Option<String>, Error> {
        self.with_env(|env, class, activity| {
            let s = env
                .call_static_method(
                    class,
                    "pasteText",
                    "(Landroid/app/Activity;)Ljava/lang/String;",
                    &[JValue::Object(activity)],
                )?
                .l()?;
            if s.is_null() {
                return Ok(None);
            }
            let text: String = env.get_string(&JString::from(s))?.into();
            Ok(Some(text).filter(|t| !t.is_empty()))
        })
    }

    pub fn set_secure(&self, on: bool) -> Result<(), Error> {
        self.with_env(|env, class, activity| {
            env.call_static_method(
                class,
                "setSecure",
                "(Landroid/app/Activity;Z)V",
                &[JValue::Object(activity), JValue::Bool(u8::from(on))],
            )?;
            Ok(())
        })
    }

    pub fn availability(&self) -> Result<Availability, Error> {
        let code = self.with_env(|env, class, activity| {
            env.call_static_method(
                class,
                "authAvailability",
                "(Landroid/app/Activity;)I",
                &[JValue::Object(activity)],
            )?
            .i()
        })?;
        Ok(match code {
            0 => Availability::Ready,
            1 => Availability::NoScreenLock,
            _ => Availability::Unavailable,
        })
    }

    pub fn key_exists(&self) -> Result<bool, Error> {
        self.with_env(|env, class, _| env.call_static_method(class, "keyExists", "()Z", &[])?.z())
    }

    pub fn create_key(&self) -> Result<bool, Error> {
        self.with_env(|env, class, _| env.call_static_method(class, "createKey", "()Z", &[])?.z())
    }

    pub fn delete_key(&self) -> Result<(), Error> {
        self.with_env(|env, class, _| {
            env.call_static_method(class, "deleteKey", "()V", &[])?;
            Ok(())
        })
    }

    pub fn device_key(&self) -> Result<Option<Vec<u8>>, Error> {
        self.with_env(|env, class, _| {
            let key = env.call_static_method(class, "deviceKeyPublic", "()[B", &[])?.l()?;
            if key.is_null() {
                return Ok(None);
            }
            Ok(Some(env.convert_byte_array(JByteArray::from(key))?))
        })
    }

    pub fn create_device_key(&self) -> Result<Vec<u8>, Error> {
        self.with_env(|env, class, _| {
            let key = env.call_static_method(class, "createDeviceKey", "()[B", &[])?.l()?;
            env.convert_byte_array(JByteArray::from(key))
        })
    }

    pub fn delete_device_key(&self) -> Result<(), Error> {
        self.with_env(|env, class, _| {
            env.call_static_method(class, "deleteDeviceKey", "()V", &[])?;
            Ok(())
        })
    }

    pub fn sign_with_device_key(&self, data: &[u8], prompt: Prompt<'_>, done: Done) {
        self.prompt("signWithDeviceKey", data, prompt, done);
    }

    fn prompt(&self, method: &str, input: &[u8], prompt: Prompt<'_>, done: Done) {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut p) = pending().lock() {
            p.insert(id, done);
        }
        let started = self.with_env(|env, class, activity| {
            let data = env.byte_array_from_slice(input)?;
            let title = env.new_string(prompt.title)?;
            let subtitle = env.new_string(prompt.subtitle)?;
            env.call_static_method(
                class,
                method,
                "(Landroid/app/Activity;J[BLjava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(activity),
                    JValue::Long(id),
                    JValue::Object(&data),
                    JValue::Object(&title),
                    JValue::Object(&subtitle),
                ],
            )?;
            Ok(())
        });
        if let Err(e) = started {
            // The Java side never got the request: answer it here.
            if let Some(done) = pending().lock().ok().and_then(|mut p| p.remove(&id)) {
                done(Err(AuthError::Failed(e.0)));
            }
        }
    }

    /// Registers `done` and runs `call` with its request id (returned); if the call fails,
    /// answers `done` with the error at once.
    fn pending_call(
        &self,
        done: Done,
        call: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>, jlong) -> jni::errors::Result<()>,
    ) -> i64 {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut p) = pending().lock() {
            p.insert(id, done);
        }
        if let Err(e) = self.with_env(|env, class, activity| call(env, class, activity, id))
            && let Some(done) = pending().lock().ok().and_then(|mut p| p.remove(&id))
        {
            done(Err(AuthError::Failed(e.0)));
        }
        id
    }

    pub fn save_document(&self, name: &str, bytes: &[u8], done: Done) {
        self.pending_call(done, |env, class, activity, id| {
            let name = env.new_string(name)?;
            let data = env.byte_array_from_slice(bytes)?;
            env.call_static_method(
                class,
                "saveDocument",
                "(Landroid/app/Activity;JLjava/lang/String;[B)V",
                &[JValue::Object(activity), JValue::Long(id), JValue::Object(&name), JValue::Object(&data)],
            )?;
            Ok(())
        });
    }

    pub fn open_document(&self, done: Done) {
        self.pending_call(done, |env, class, activity, id| {
            env.call_static_method(
                class,
                "openDocument",
                "(Landroid/app/Activity;J)V",
                &[JValue::Object(activity), JValue::Long(id)],
            )?;
            Ok(())
        });
    }

    pub fn has_camera(&self) -> bool {
        self.with_env(|env, class, activity| {
            env.call_static_method(
                class,
                "hasCamera",
                "(Landroid/app/Activity;)Z",
                &[JValue::Object(activity)],
            )?
            .z()
        })
        .unwrap_or(false)
    }

    pub fn scan_qr(&self, done: Done) {
        self.pending_call(done, |env, class, activity, id| {
            env.call_static_method(
                class,
                "scanQr",
                "(Landroid/app/Activity;J)V",
                &[JValue::Object(activity), JValue::Long(id)],
            )?;
            Ok(())
        });
    }

    pub fn sign_in(&self, url: &str, state: &str, done: Done) {
        self.cancel_sign_in();
        let id = self.pending_call(done, |env, class, activity, id| {
            let url = env.new_string(url)?;
            let state = env.new_string(state)?;
            env.call_static_method(
                class,
                "signIn",
                "(Landroid/app/Activity;JLjava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(activity), JValue::Long(id), JValue::Object(&url), JValue::Object(&state)],
            )?;
            Ok(())
        });
        if let Ok(mut s) = self.sign_in.lock() {
            *s = Some(id);
        }
    }

    pub fn cancel_sign_in(&self) {
        let id = self.sign_in.lock().ok().and_then(|mut s| s.take());
        if let Some(done) = id.and_then(|id| pending().lock().ok().and_then(|mut p| p.remove(&id))) {
            done(Err(AuthError::Cancelled));
        }
    }

    pub fn share_file(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        self.with_env(|env, class, activity| {
            let name = env.new_string(name)?;
            let data = env.byte_array_from_slice(bytes)?;
            env.call_static_method(
                class,
                "shareFile",
                "(Landroid/app/Activity;Ljava/lang/String;[B)V",
                &[JValue::Object(activity), JValue::Object(&name), JValue::Object(&data)],
            )?;
            Ok(())
        })
    }

    pub fn seal(&self, plaintext: &[u8], prompt: Prompt<'_>, done: Done) {
        self.prompt("encrypt", plaintext, prompt, done);
    }

    pub fn open(&self, sealed: &[u8], prompt: Prompt<'_>, done: Done) {
        self.prompt("decrypt", sealed, prompt, done);
    }
}
