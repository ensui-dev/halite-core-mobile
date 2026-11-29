//! The Halite app (Slint): the authenticator on an encrypted vault.
//!
//! Screens: setup (first start), locked (the system prompt opens the vault), key lost
//! (restore or start over), codes, add an account, settings. The vault logic is in
//! [`session`]; this module wires it to the UI, the clock and the app's lifecycle
//! (auto-lock one minute after leaving the app).

pub mod session;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use halite_app_core::vault::Store;
use halite_app_core::{Accounts, DataKey, unix_now};
use halite_app_platform::Platform;
use session::{Created, Phase, Session, SessionError};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

/// Code Slint generates from `ui/app.slint` (not ours to lint).
#[allow(missing_docs, clippy::all, clippy::pedantic)]
mod ui {
    slint::include_modules!();
}
use ui::{AppWindow, CodeRow};

/// Measurement builds (`HALITE_APP_DEMO=1` at build time) open on the 200 demo accounts.
const START_WITH_DEMO: bool = option_env!("HALITE_APP_DEMO").is_some();

/// How long the app may stay in the background before it locks itself (decided for M1).
pub const AUTO_LOCK_AFTER: Duration = Duration::from_secs(60);

// Page numbers (see ui/app.slint).
const PAGE_CODES: i32 = 0;
const PAGE_SETUP: i32 = 3;
const PAGE_LOCKED: i32 = 4;
const PAGE_KEY_LOST: i32 = 5;
const PAGE_EDIT: i32 = 6;

/// The app's lifecycle as the platform reports it: when it left the screen.
#[derive(Debug, Default)]
pub struct Lifecycle {
    left_at: Cell<Option<Instant>>,
    returned: Cell<bool>,
}

impl Lifecycle {
    /// The app left the screen (paused).
    pub fn left(&self) {
        if self.left_at.get().is_none() {
            self.left_at.set(Some(Instant::now()));
        }
    }

    /// The app is back on screen (resumed).
    pub fn back(&self) {
        self.returned.set(true);
    }
}

/// A system prompt's answer, handed from the platform's thread to the event loop.
enum Outcome {
    Created(Result<Created, SessionError>),
    Opened(Result<DataKey, SessionError>),
}

type Mailbox = Arc<Mutex<Option<Outcome>>>;

/// Puts the answer in the mailbox and wakes the event loop (`prompt-done`).
fn deliver(mailbox: &Mailbox, weak: &slint::Weak<AppWindow>, outcome: Outcome) {
    if let Ok(mut m) = mailbox.lock() {
        *m = Some(outcome);
    }
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = weak.upgrade() {
            app.invoke_prompt_done();
        }
    });
}

struct Ui {
    session: Session,
    demo: Accounts,
    show_demo: bool,
    step: u64,
    /// The search box's text.
    query: String,
    /// The account open in the editor.
    editing: Option<u64>,
}

impl Ui {
    fn shown(&self) -> Option<&Accounts> {
        if self.show_demo { Some(&self.demo) } else { self.session.accounts() }
    }
}

fn rows_at(accounts: &Accounts, query: &str, now: u64) -> Vec<CodeRow> {
    accounts
        .matching(query)
        .into_iter()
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

/// The desktop's data directory (development): `$HALITE_APP_DATA`, else
/// `$XDG_DATA_HOME/halite-app-dev`, else `~/.local/share/halite-app-dev`.
#[cfg(not(target_os = "android"))]
#[must_use]
pub fn desktop_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("HALITE_APP_DATA") {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("XDG_DATA_HOME").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"),
        PathBuf::from,
    );
    base.join("halite-app-dev")
}

/// Runs the app on the desktop with the development stand-in platform (it protects
/// nothing; the vault lives in [`desktop_data_dir`]).
///
/// # Errors
/// When the platform can't create the window.
#[cfg(not(target_os = "android"))]
pub fn run() -> Result<(), slint::PlatformError> {
    let dir = desktop_data_dir();
    let _ = std::fs::create_dir_all(&dir);
    eprintln!(
        "development build: the desktop has no keystore; the vault in {} is NOT protected",
        dir.display()
    );
    run_with(
        Platform::desktop_persistent(dir.join("dev-keystore")),
        dir.join("vault"),
        &Rc::new(Lifecycle::default()),
    )
}

/// Builds the window and runs the event loop: the vault in `vault_dir`, prompts and the
/// clipboard through `platform`, auto-lock from `lifecycle`.
///
/// # Errors
/// When the platform can't create the window.
#[allow(clippy::too_many_lines)] // Wiring, one callback after another.
pub fn run_with(
    platform: Platform,
    vault_dir: PathBuf,
    lifecycle: &Rc<Lifecycle>,
) -> Result<(), slint::PlatformError> {
    let platform = Arc::new(platform);
    // Codes on screen: no screenshots, no preview in the recent-apps view.
    if let Err(e) = platform.set_secure(true) {
        eprintln!("cannot block screenshots: {e}");
    }
    let app = AppWindow::new()?;
    app.set_version(env!("CARGO_PKG_VERSION").into());
    let state = Rc::new(RefCell::new(Ui {
        session: Session::new(Store::new(vault_dir), platform.clone()),
        demo: Accounts::demo(200),
        show_demo: START_WITH_DEMO,
        step: 0,
        query: String::new(),
        editing: None,
    }));
    app.set_demo(START_WITH_DEMO);
    let rows = Rc::new(VecModel::<CodeRow>::default());
    app.set_rows(ModelRc::from(rows.clone()));

    // Rebuild the rows (new codes) when the 30-second step changes or the list changes;
    // otherwise only the countdown moves.
    let refresh = {
        let (weak, state, rows) = (app.as_weak(), state.clone(), rows.clone());
        Rc::new(move |force: bool| {
            let Some(app) = weak.upgrade() else { return };
            let now = unix_now();
            let mut s = state.borrow_mut();
            app.set_seconds_left(i32::try_from(30 - now % 30).unwrap_or(30));
            if force || s.step != now / 30 {
                s.step = now / 30;
                let fresh = s.shown().map_or_else(Vec::new, |a| rows_at(a, &s.query, now));
                app.set_account_count(
                    s.shown().map_or(0, |a| i32::try_from(a.items().len()).unwrap_or(i32::MAX)),
                );
                if rows.row_count() == fresh.len() {
                    for (i, r) in fresh.into_iter().enumerate() {
                        rows.set_row_data(i, r);
                    }
                } else {
                    rows.set_vec(fresh);
                }
            }
        })
    };

    // Shows the page for the session's phase.
    let show_phase = {
        let (weak, state, refresh) = (app.as_weak(), state.clone(), refresh.clone());
        Rc::new(move || {
            let Some(app) = weak.upgrade() else { return };
            let phase = state.borrow().session.phase();
            app.set_busy(false);
            if phase != Phase::Unlocked {
                // Nothing about the accounts stays on screen behind the lock.
                state.borrow_mut().query.clear();
                state.borrow_mut().editing = None;
                for clear in [
                    AppWindow::set_search,
                    AppWindow::set_add_text,
                    AppWindow::set_edit_issuer,
                    AppWindow::set_edit_account,
                ] {
                    clear(&app, SharedString::new());
                }
                app.set_editing(false);
            }
            match phase {
                Phase::Setup => app.set_page(PAGE_SETUP),
                Phase::Locked => app.set_page(PAGE_LOCKED),
                Phase::Unlocked => app.set_page(PAGE_CODES),
            }
            refresh(true);
        })
    };

    // A prompt's answer arrives through the mailbox; this finishes the step on the loop.
    let mailbox: Mailbox = Arc::default();
    {
        let (weak, state, show_phase, mailbox) =
            (app.as_weak(), state.clone(), show_phase.clone(), mailbox.clone());
        app.on_prompt_done(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(outcome) = mailbox.lock().ok().and_then(|mut m| m.take()) else { return };
            let result = match outcome {
                Outcome::Created(c) => c.and_then(|c| state.borrow_mut().session.finish_setup(c)),
                Outcome::Opened(k) => k.and_then(|k| state.borrow_mut().session.finish_unlock(k)),
            };
            finish(&app, result, &show_phase);
        });
    }

    // Unlock: the prompt, then the vault.
    let unlock = {
        let (weak, state, show_phase, mailbox) =
            (app.as_weak(), state.clone(), show_phase.clone(), mailbox.clone());
        Rc::new(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_busy() {
                return;
            }
            app.set_busy(true);
            app.set_status(SharedString::new());
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            let started = state
                .borrow()
                .session
                .begin_unlock(move |opened| deliver(&mailbox2, &weak2, Outcome::Opened(opened)));
            if let Err(e) = started {
                finish(&app, Err(e), &show_phase);
            }
        })
    };

    let tick = {
        let (weak, state, refresh, show_phase, lifecycle) =
            (app.as_weak(), state.clone(), refresh.clone(), show_phase.clone(), lifecycle.clone());
        let unlock = unlock.clone();
        move || {
            refresh(false);
            // Auto-lock: one minute after leaving the app, even while still in the
            // background, so the codes leave memory.
            if let Some(left) = lifecycle.left_at.get() {
                if left.elapsed() >= AUTO_LOCK_AFTER && state.borrow().session.phase() == Phase::Unlocked {
                    state.borrow_mut().session.lock();
                    show_phase();
                }
                if lifecycle.returned.replace(false) {
                    lifecycle.left_at.set(None);
                    // Back on a locked vault: ask right away.
                    if weak.upgrade().is_some_and(|a| a.get_page() == PAGE_LOCKED) {
                        unlock();
                    }
                }
            }
        }
    };
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(250), tick);

    {
        let (weak, state, show_phase, mailbox) =
            (app.as_weak(), state.clone(), show_phase.clone(), mailbox.clone());
        app.on_setup(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_busy() {
                return;
            }
            app.set_busy(true);
            app.set_status(SharedString::new());
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            let started = state
                .borrow()
                .session
                .begin_setup(move |created| deliver(&mailbox2, &weak2, Outcome::Created(created)));
            if let Err(e) = started {
                finish(&app, Err(e), &show_phase);
            }
        });
    }
    {
        let unlock = unlock.clone();
        app.on_unlock(move || unlock());
    }
    {
        let (state, show_phase) = (state.clone(), show_phase.clone());
        app.on_lock(move || {
            state.borrow_mut().session.lock();
            show_phase();
        });
    }
    {
        let (weak, state, show_phase) = (app.as_weak(), state.clone(), show_phase.clone());
        app.on_start_over(move || {
            let Some(app) = weak.upgrade() else { return };
            let done = state.borrow_mut().session.start_over();
            match done {
                Ok(()) => {
                    app.set_status(SharedString::new());
                    show_phase();
                }
                Err(e) => app.set_status(e.to_string().into()),
            }
        });
    }
    {
        let (weak, state, refresh) = (app.as_weak(), state.clone(), refresh.clone());
        app.on_add_uri(move |uri| {
            let Some(app) = weak.upgrade() else { return };
            let added = state.borrow_mut().session.add_uri(&uri);
            match added {
                Ok(_) => {
                    state.borrow_mut().show_demo = false;
                    app.set_demo(false);
                    app.set_add_error(SharedString::new());
                    app.set_add_text(SharedString::new());
                    app.set_page(PAGE_CODES);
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
                s.shown()
                    .and_then(|a| a.items().iter().find(|a| a.id == id).map(|a| a.code_at(unix_now()).digits))
            };
            let Some(digits) = digits else { return };
            match platform.copy_sensitive(&digits) {
                Ok(()) => show_toast(&app, "Code copied"),
                Err(e) => show_toast(&app, &format!("Copying failed: {e}")),
            }
        });
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        app.on_search_changed(move |text| {
            state.borrow_mut().query = text.to_string();
            refresh(true);
        });
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_open_editor(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if s.show_demo {
                drop(s);
                return show_toast(&app, "Demo accounts can't be edited");
            }
            let id = u64::try_from(id).unwrap_or(0);
            let Some(a) = s.session.accounts().and_then(|a| a.items().iter().find(|a| a.id == id)) else {
                return;
            };
            app.set_edit_issuer(a.issuer.as_str().into());
            app.set_edit_account(a.account.as_str().into());
            s.editing = Some(id);
            app.set_edit_error(SharedString::new());
            app.set_confirm_delete(false);
            app.set_page(PAGE_EDIT);
        });
    }
    {
        let (weak, state, refresh) = (app.as_weak(), state.clone(), refresh.clone());
        app.on_save_edit(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(id) = state.borrow().editing else { return };
            let saved = state.borrow_mut().session.edit(id, &app.get_edit_issuer(), &app.get_edit_account());
            match saved {
                Ok(()) => {
                    app.set_page(PAGE_CODES);
                    refresh(true);
                    show_toast(&app, "Saved");
                }
                Err(e) => app.set_edit_error(e.to_string().into()),
            }
        });
    }
    {
        let (weak, state, refresh) = (app.as_weak(), state.clone(), refresh.clone());
        app.on_delete_account(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(id) = state.borrow_mut().editing.take() else { return };
            let removed = state.borrow_mut().session.remove(id);
            match removed {
                Ok(()) => {
                    app.set_page(PAGE_CODES);
                    refresh(true);
                    show_toast(&app, "Account deleted");
                }
                Err(e) => app.set_edit_error(e.to_string().into()),
            }
        });
    }
    {
        let (weak, platform) = (app.as_weak(), platform.clone());
        app.on_paste(move || {
            let Some(app) = weak.upgrade() else { return };
            match platform.paste_text() {
                Ok(Some(text)) => {
                    app.set_add_text(text.trim().into());
                    app.set_add_error(SharedString::new());
                }
                Ok(None) => show_toast(&app, "The clipboard is empty"),
                Err(e) => show_toast(&app, &format!("Couldn't read the clipboard: {e}")),
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_scan(move || {
            if let Some(app) = weak.upgrade() {
                show_toast(&app, "Scanning comes next (M1-S6)");
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_restore(move || {
            if let Some(app) = weak.upgrade() {
                show_toast(&app, "Restoring a backup comes with backups (M1-S7)");
            }
        });
    }

    show_phase();
    // A locked vault at start: ask right away (once the window is up).
    if state.borrow().session.phase() == Phase::Locked {
        Timer::single_shot(Duration::from_millis(300), move || unlock());
    }
    app.run()
}

/// Ends a setup or unlock attempt: on success the phase's page, else the reason (and the
/// key-lost page when only restoring or starting over can help).
fn finish(app: &AppWindow, result: Result<(), SessionError>, show_phase: &Rc<impl Fn()>) {
    app.set_busy(false);
    match result {
        Ok(()) => show_phase(),
        Err(e) if e.key_lost() => {
            app.set_status(e.to_string().into());
            app.set_page(PAGE_KEY_LOST);
        }
        Err(e) => app.set_status(e.to_string().into()),
    }
}

/// Android entry point (NativeActivity, through android-activity).
#[cfg(target_os = "android")]
#[allow(unsafe_code)] // The symbol must keep its name for NativeActivity to find it.
#[allow(clippy::no_mangle_with_rust_abi)] // android-activity calls it from Rust, with the Rust ABI.
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    use slint::android::android_activity::{MainEvent, PollEvent};

    let platform = match Platform::android(&app) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot reach the Android platform bridge: {e}");
            return;
        }
    };
    let Some(data) = app.internal_data_path() else {
        eprintln!("no private storage for the vault");
        return;
    };
    let lifecycle = Rc::new(Lifecycle::default());
    let events = lifecycle.clone();
    let listener = move |event: &PollEvent<'_>| match event {
        PollEvent::Main(MainEvent::Pause) => events.left(),
        PollEvent::Main(MainEvent::Resume { .. }) => events.back(),
        _ => {}
    };
    if let Err(e) = slint::android::init_with_event_listener(app, listener) {
        eprintln!("cannot start Slint on Android: {e}");
        return;
    }
    if let Err(e) = run_with(platform, data.join("vault"), &lifecycle) {
        eprintln!("the app stopped: {e}");
    }
}
