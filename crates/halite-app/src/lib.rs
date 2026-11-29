//! The Halite app (Slint): the authenticator's screens (codes with a countdown, add from
//! an `otpauth://` link, settings) on the shared `halite-app-core`. M1 adds the encrypted
//! vault, biometric unlock, QR scanning and backups.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use halite_app_core::{Accounts, unix_now};
use halite_app_platform::{Availability, Platform, Prompt};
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

/// Builds the window and runs the event loop, with the desktop stand-in platform.
///
/// # Errors
/// When the platform can't create the window.
#[cfg(not(target_os = "android"))]
pub fn run() -> Result<(), slint::PlatformError> {
    run_with(Platform::desktop())
}

/// Builds the window and runs the event loop on `platform`.
///
/// # Errors
/// When the platform can't create the window.
pub fn run_with(platform: Platform) -> Result<(), slint::PlatformError> {
    let platform = Arc::new(platform);
    // Codes on screen: no screenshots, no preview in the recent-apps view.
    if let Err(e) = platform.set_secure(true) {
        eprintln!("cannot block screenshots: {e}");
    }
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
        let (weak, state, platform) = (app.as_weak(), state.clone(), platform.clone());
        app.on_copy(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let digits = {
                let s = state.borrow();
                let id = u64::try_from(id).unwrap_or(0);
                s.shown().items().iter().find(|a| a.id == id).map(|a| a.code_at(unix_now()).digits)
            };
            let Some(digits) = digits else { return };
            match platform.copy_sensitive(&digits) {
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
    {
        let (weak, platform) = (app.as_weak(), platform.clone());
        app.on_check_vault_key(move || check_vault_key(&weak, &platform));
    }
    app.run()
}

/// A temporary check for S2 (Settings → "Test the vault key"): creates the key if needed,
/// seals a test secret behind the prompt, opens it behind a second prompt, and compares.
fn check_vault_key(weak: &slint::Weak<AppWindow>, platform: &Arc<Platform>) {
    let Some(app) = weak.upgrade() else { return };
    let say = |text: String| {
        let weak = weak.clone();
        move || {
            if let Some(app) = weak.upgrade() {
                app.set_check_result(text.into());
            }
        }
    };
    match platform.availability() {
        Ok(Availability::Ready) => {}
        Ok(Availability::NoScreenLock) => {
            return say("Set a screen lock (PIN, pattern or password) first.".into())();
        }
        Ok(Availability::Unavailable) => return say("This device can't authenticate for the key.".into())(),
        Err(e) => return say(format!("Error: {e}"))(),
    }
    let strongbox = match platform.key_exists() {
        Ok(true) => None,
        Ok(false) => match platform.create_key() {
            Ok(sb) => Some(sb),
            Err(e) => return say(format!("Couldn't create the key: {e}"))(),
        },
        Err(e) => return say(format!("Error: {e}"))(),
    };
    let created = match strongbox {
        Some(true) => "Key created in StrongBox. ",
        Some(false) => "Key created in the trusted environment. ",
        None => "",
    };
    app.set_check_result(format!("{created}Waiting for the first prompt…").into());
    let secret: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(37) ^ 0x5a).collect();
    let (weak2, platform2, created) = (weak.clone(), Arc::downgrade(platform), created.to_owned());
    platform.seal(
        &secret.clone(),
        Prompt { title: "Test the vault key", subtitle: "Step 1 of 2: seal" },
        Box::new(move |sealed| {
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(platform)) = (weak2.upgrade(), platform2.upgrade()) else { return };
                let sealed = match sealed {
                    Ok(s) => s,
                    Err(e) => return app.set_check_result(format!("{created}Sealing: {e}").into()),
                };
                app.set_check_result(
                    format!("{created}Sealed {} bytes. Waiting for the second prompt…", sealed.len()).into(),
                );
                let weak3 = app.as_weak();
                platform.open(
                    &sealed,
                    Prompt { title: "Test the vault key", subtitle: "Step 2 of 2: open" },
                    Box::new(move |opened| {
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(app) = weak3.upgrade() else { return };
                            let text = match opened {
                                Ok(o) if o == secret => {
                                    format!("{created}Works: sealed and opened, the secret matches.")
                                }
                                Ok(_) => format!("{created}Opened, but the secret doesn't match!"),
                                Err(e) => format!("{created}Opening: {e}"),
                            };
                            app.set_check_result(text.into());
                        });
                    }),
                );
            });
        }),
    );
}

/// Android entry point (NativeActivity, through android-activity).
#[cfg(target_os = "android")]
#[allow(unsafe_code)] // The symbol must keep its name for NativeActivity to find it.
#[allow(clippy::no_mangle_with_rust_abi)] // android-activity calls it from Rust, with the Rust ABI.
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let platform = match Platform::android(&app) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot reach the Android platform bridge: {e}");
            return;
        }
    };
    if let Err(e) = slint::android::init(app) {
        eprintln!("cannot start Slint on Android: {e}");
        return;
    }
    if let Err(e) = run_with(platform) {
        eprintln!("the app stopped: {e}");
    }
}
