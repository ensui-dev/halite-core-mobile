//! The Halite app (Slint): the authenticator's screens (codes with a countdown, add from
//! an `otpauth://` link, settings) on the shared `halite-app-core`. M1 adds the encrypted
//! vault, biometric unlock, QR scanning and backups.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use halite_app_core::{Accounts, unix_now};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

/// Code Slint generates from `ui/app.slint` (not ours to lint).
#[allow(missing_docs, clippy::all, clippy::pedantic)]
mod ui {
    slint::include_modules!();
}
use ui::{AppWindow, CodeRow};

/// Measurement builds (`HALITE_APP_DEMO=1` at build time) open on the 200 demo accounts.
const START_WITH_DEMO: bool = option_env!("HALITE_APP_DEMO").is_some();

struct State {
    accounts: Accounts,
    demo: Accounts,
    show_demo: bool,
    step: u64,
}

impl State {
    fn shown(&self) -> &Accounts {
        if self.show_demo { &self.demo } else { &self.accounts }
    }
}

fn rows_at(accounts: &Accounts, now: u64) -> Vec<CodeRow> {
    accounts
        .items()
        .iter()
        .map(|a| CodeRow {
            id: i32::try_from(a.id).unwrap_or(i32::MAX),
            title: a.title().into(),
            account: a.account.as_str().into(),
            code: a.code_at(now).display.into(),
        })
        .collect()
}

fn show_toast(app: &AppWindow, text: &str) {
    app.set_toast(text.into());
    let weak = app.as_weak();
    Timer::single_shot(Duration::from_secs(3), move || {
        if let Some(app) = weak.upgrade() {
            app.set_toast(SharedString::new());
        }
    });
}

/// Builds the window and runs the event loop.
///
/// # Errors
/// When the platform can't create the window.
pub fn run() -> Result<(), slint::PlatformError> {
    run_with(|_| Err("copying needs platform code on this system".into()))
}

/// Like [`run`], with the platform's way to copy a code (marked sensitive) to the clipboard.
///
/// # Errors
/// When the platform can't create the window.
pub fn run_with(
    copy_code: impl Fn(&str) -> Result<(), String> + 'static,
) -> Result<(), slint::PlatformError> {
    let app = AppWindow::new()?;
    app.set_version(env!("CARGO_PKG_VERSION").into());
    let state = Rc::new(RefCell::new(State {
        accounts: Accounts::default(),
        demo: Accounts::demo(200),
        show_demo: START_WITH_DEMO,
        step: 0,
    }));
    app.set_demo(START_WITH_DEMO);
    let rows = Rc::new(VecModel::<CodeRow>::default());
    app.set_rows(ModelRc::from(rows.clone()));

    // Rebuild the rows (new codes) when the 30-second step changes or the list changes;
    // otherwise only the countdown moves.
    let refresh = {
        let (weak, state, rows) = (app.as_weak(), state.clone(), rows.clone());
        move |force: bool| {
            let Some(app) = weak.upgrade() else { return };
            let now = unix_now();
            let mut s = state.borrow_mut();
            app.set_seconds_left(i32::try_from(30 - now % 30).unwrap_or(30));
            if force || s.step != now / 30 {
                s.step = now / 30;
                let fresh = rows_at(s.shown(), now);
                if rows.row_count() == fresh.len() {
                    for (i, r) in fresh.into_iter().enumerate() {
                        rows.set_row_data(i, r);
                    }
                } else {
                    rows.set_vec(fresh);
                }
            }
        }
    };
    let refresh = Rc::new(refresh);
    refresh(true);
    let timer = Timer::default();
    {
        let refresh = refresh.clone();
        timer.start(TimerMode::Repeated, Duration::from_millis(250), move || refresh(false));
    }

    {
        let (weak, state, refresh) = (app.as_weak(), state.clone(), refresh.clone());
        app.on_add_uri(move |uri| {
            let Some(app) = weak.upgrade() else { return };
            let added = state.borrow_mut().accounts.add_uri(&uri);
            match added {
                Ok(_) => {
                    state.borrow_mut().show_demo = false;
                    app.set_demo(false);
                    app.set_add_error(SharedString::new());
                    app.set_page(0);
                    refresh(true);
                    show_toast(&app, "Account added");
                }
                Err(e) => app.set_add_error(e.to_string().into()),
            }
        });
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        app.on_demo_toggled(move |on| {
            state.borrow_mut().show_demo = on;
            refresh(true);
        });
    }
    {
        let weak = app.as_weak();
        let state = state.clone();
        app.on_copy(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let digits = {
                let s = state.borrow();
                let id = u64::try_from(id).unwrap_or(0);
                s.shown().items().iter().find(|a| a.id == id).map(|a| a.code_at(unix_now()).digits)
            };
            let Some(digits) = digits else { return };
            match copy_code(&digits) {
                Ok(()) => show_toast(&app, "Code copied"),
                Err(e) => show_toast(&app, &format!("Copying failed: {e}")),
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_scan(move || {
            if let Some(app) = weak.upgrade() {
                show_toast(&app, "Scanning needs camera access (planned for M1)");
            }
        });
    }
    app.run()
}

/// Android entry point (NativeActivity, through android-activity).
#[cfg(target_os = "android")]
#[allow(unsafe_code)] // The symbol must keep its name for NativeActivity to find it.
#[allow(clippy::no_mangle_with_rust_abi)] // android-activity calls it from Rust, with the Rust ABI.
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    if let Err(e) = slint::android::init(app.clone()) {
        eprintln!("cannot start Slint on Android: {e}");
        return;
    }
    if let Err(e) = run_with(move |code| android_clipboard::copy_sensitive(&app, code)) {
        eprintln!("the app stopped: {e}");
    }
}

/// The clipboard on Android, through JNI: `ClipboardManager.setPrimaryClip` with the clip
/// marked sensitive (`ClipDescription.EXTRA_IS_SENSITIVE`), so Android 13+ doesn't show
/// the code in its clipboard preview. The only unsafe code: turning the VM and activity
/// pointers android-activity hands us into JNI handles.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
mod android_clipboard {
    use jni::JavaVM;
    use jni::objects::{JObject, JValue};

    pub fn copy_sensitive(app: &slint::android::AndroidApp, text: &str) -> Result<(), String> {
        // SAFETY: android-activity guarantees both pointers are valid for the app's lifetime.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
        let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
        let result = (|| -> jni::errors::Result<()> {
            let service = env.new_string("clipboard")?;
            let manager = env
                .call_method(
                    &activity,
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(&service)],
                )?
                .l()?;
            let label = env.new_string("Halite code")?;
            let value = env.new_string(text)?;
            let clip = env
                .call_static_method(
                    "android/content/ClipData",
                    "newPlainText",
                    "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                    &[JValue::Object(&label), JValue::Object(&value)],
                )?
                .l()?;
            let description =
                env.call_method(&clip, "getDescription", "()Landroid/content/ClipDescription;", &[])?.l()?;
            let extras = env.new_object("android/os/PersistableBundle", "()V", &[])?;
            let key = env.new_string("android.content.extra.IS_SENSITIVE")?;
            env.call_method(
                &extras,
                "putBoolean",
                "(Ljava/lang/String;Z)V",
                &[JValue::Object(&key), JValue::Bool(1)],
            )?;
            env.call_method(
                &description,
                "setExtras",
                "(Landroid/os/PersistableBundle;)V",
                &[JValue::Object(&extras)],
            )?;
            env.call_method(
                &manager,
                "setPrimaryClip",
                "(Landroid/content/ClipData;)V",
                &[JValue::Object(&clip)],
            )?;
            Ok(())
        })();
        if result.is_err() && env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        result.map_err(|e| e.to_string())
    }
}
