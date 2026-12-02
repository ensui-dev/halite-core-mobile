//! The Halite app (Slint): the authenticator on an encrypted vault.
//!
//! Screens: setup (first start), locked (the system prompt opens the vault), key lost
//! (restore or start over), codes, add an account, settings. The vault logic is in
//! [`session`]; this module wires it to the UI, the clock and the app's lifecycle
//! (auto-lock one minute after leaving the app).

pub mod board;
pub mod session;
pub mod suite;
#[cfg(test)]
mod ui_tests;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use halite_app_core::vault::Store;
use halite_app_core::{Accounts, DataKey, unix_now};
use halite_app_platform::Platform;
use session::{BackupNeed, Created, Phase, Session, SessionError};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use suite::{ActError, Acted, FetchError, Fetched, SignInError, Suite, View, Want};
use zeroize::Zeroizing;

/// Code Slint generates from `ui/app.slint` (not ours to lint).
#[allow(missing_docs, clippy::all, clippy::pedantic)]
mod ui {
    slint::include_modules!();
}
use ui::{AppWindow, CodeRow, SuiteRow};

/// Measurement builds (`HALITE_APP_DEMO=1` at build time) open on the 200 demo accounts.
const START_WITH_DEMO: bool = option_env!("HALITE_APP_DEMO").is_some();

/// Development tools (the demo accounts) appear in debug and measurement builds only.
const DEV_TOOLS: bool = cfg!(debug_assertions) || START_WITH_DEMO;

/// How long the app may stay in the background before it locks itself (decided for M1).
pub const AUTO_LOCK_AFTER: Duration = Duration::from_secs(60);

// Page numbers (see ui/app.slint).
const PAGE_CODES: i32 = 0;
const PAGE_SETUP: i32 = 3;
const PAGE_LOCKED: i32 = 4;
const PAGE_KEY_LOST: i32 = 5;
const PAGE_EDIT: i32 = 6;
const PAGE_BACKUP: i32 = 7;
const PAGE_RESTORE: i32 = 8;
const PAGE_SUITE: i32 = 9;
const PAGE_PROJECT: i32 = 10;
const PAGE_JOB: i32 = 11;

/// The most of a job's log kept on screen, in bytes (the end of it).
const MAX_LOG: usize = 64 * 1024;

/// How often the Suite page reads the dashboard while it's on screen (decided for M2).
pub const SUITE_POLL: Duration = Duration::from_secs(5);

/// The app's lifecycle as the platform reports it: when it left the screen.
#[derive(Debug, Default)]
pub struct Lifecycle {
    left_at: Cell<Option<Instant>>,
    returned: Cell<bool>,
}

/// What the clock tick should do about the app's absence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Due {
    /// Away long enough: lock (if unlocked).
    lock: bool,
    /// Back on screen: ask to unlock if locked.
    returned: bool,
}

impl Lifecycle {
    /// The app left the screen (paused): a new absence starts. A resume reported before it
    /// (Android reports one at launch, with no pause before it) no longer counts.
    pub fn left(&self) {
        self.left_at_time(Instant::now());
    }

    fn left_at_time(&self, now: Instant) {
        if self.left_at.get().is_none() {
            self.left_at.set(Some(now));
            self.returned.set(false);
        }
    }

    /// The app is back on screen (resumed). Counts only after a pause.
    pub fn back(&self) {
        if self.left_at.get().is_some() {
            self.returned.set(true);
        }
    }

    /// At each tick: whether to lock (away at least [`AUTO_LOCK_AFTER`]) and whether the app
    /// just came back (the absence ends).
    fn due(&self, now: Instant) -> Due {
        let Some(left) = self.left_at.get() else { return Due::default() };
        let lock = now.saturating_duration_since(left) >= AUTO_LOCK_AFTER;
        let returned = self.returned.replace(false);
        if returned {
            self.left_at.set(None);
        }
        Due { lock, returned }
    }
}

/// A system prompt's answer, handed from the platform's thread to the event loop.
enum Outcome {
    Created(Result<Created, SessionError>),
    Opened(Result<DataKey, SessionError>),
    /// A backup was encrypted (off the event loop); `share` says where it goes next.
    Encrypted {
        file: Result<Vec<u8>, SessionError>,
        share: bool,
    },
    /// The file picker saved the backup (or not).
    Saved(Result<(), SessionError>),
    /// The file picker returned a file to restore.
    Picked(Result<Vec<u8>, SessionError>),
    /// A backup was decrypted (off the event loop).
    Decrypted(Result<Accounts, SessionError>),
    /// The scanner found a setup link (it holds the secret), or ended without one.
    Scanned(Result<Zeroizing<String>, SessionError>),
    /// Signing in through Halite ID ended.
    SignedIn(Result<halite_app_net::Session, SignInError>),
    /// A read for the Suite pages ended.
    Fetched(Box<Fetched>),
    /// A deploy, rollback or abandon ended.
    Acted(Box<Acted>),
}

/// Reads for the Suite pages (see `read_suite` in [`build`]).
type ReadSuite = dyn Fn();

/// Answers waiting for the event loop, oldest first (one `prompt-done` per answer).
type Mailbox = Arc<Mutex<VecDeque<Outcome>>>;

/// Puts the answer in the mailbox and wakes the event loop (`prompt-done`).
fn deliver(mailbox: &Mailbox, weak: &slint::Weak<AppWindow>, outcome: Outcome) {
    if let Ok(mut m) = mailbox.lock() {
        m.push_back(outcome);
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
    /// The backup file chosen on the restore page.
    restore_file: Option<Vec<u8>>,
    /// A dashboard read is under way.
    suite_fetching: bool,
    /// When the last dashboard read ended.
    suite_read_at: Option<Instant>,
    /// What the Suite pages show (the dashboard, a project or a job).
    want: Want,
    /// The job page's log so far, how many bytes of it the server has sent, and whether
    /// the job has ended (no more to read).
    job_log: String,
    job_offset: u64,
    job_done: bool,
    /// The project on its page, as last read (to tell deploys from rollbacks).
    project: Option<halite_app_net::ProjectDetail>,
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
/// `$XDG_DATA_HOME/halite-app-desktop`, else `~/.local/share/halite-app-desktop`.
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
    base.join("halite-app-desktop")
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
    // Halite ID: the in-memory stand-in (the real one doesn't issue tokens for the app yet).
    let identity = Arc::new(halite_app_net::fake::FakeSuite::new());
    let browser = identity.clone();
    let platform = Platform::desktop_persistent(dir.join("dev-keystore"))
        .with_browser(move |url| browser.authorize(url));
    run_with(
        platform,
        dir.join("vault"),
        &Suite::new(identity, halite_app_net::fake::config()),
        &Rc::new(Lifecycle::default()),
    )
}

/// Builds the window and runs the event loop: the vault in `vault_dir`, prompts and the
/// clipboard through `platform`, signing in to `suite`, auto-lock from `lifecycle`.
///
/// # Errors
/// When the platform can't create the window.
pub fn run_with(
    platform: Platform,
    vault_dir: PathBuf,
    suite: &Arc<Suite>,
    lifecycle: &Rc<Lifecycle>,
) -> Result<(), slint::PlatformError> {
    build(platform, vault_dir, suite, lifecycle)?.window.run()
}

/// The window with every callback wired, and the timer that drives it.
struct App {
    window: AppWindow,
    /// The codes' clock and auto-lock (stops when dropped).
    _tick: Timer,
}

/// Builds and wires the window (what [`run_with`] runs; the UI tests drive it directly).
#[allow(clippy::too_many_lines)] // Wiring, one callback after another.
fn build(
    platform: Platform,
    vault_dir: PathBuf,
    suite: &Arc<Suite>,
    lifecycle: &Rc<Lifecycle>,
) -> Result<App, slint::PlatformError> {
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
        restore_file: None,
        suite_fetching: false,
        suite_read_at: None,
        want: Want::Dashboard,
        job_log: String::new(),
        job_offset: 0,
        job_done: false,
        project: None,
    }));
    app.set_demo(START_WITH_DEMO);
    app.set_dev_tools(DEV_TOOLS);
    let rows = Rc::new(VecModel::<CodeRow>::default());
    app.set_rows(ModelRc::from(rows.clone()));
    let board = Board::new(&app);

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
                // The banner: accounts changed since the last backup.
                app.set_backup_stale(s.session.backup_need() == BackupNeed::Stale);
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
        let (weak, state, refresh, platform, board) =
            (app.as_weak(), state.clone(), refresh.clone(), platform.clone(), board.clone());
        Rc::new(move || {
            let Some(app) = weak.upgrade() else { return };
            let phase = state.borrow().session.phase();
            app.set_busy(false);
            show_suite(&app, &state.borrow().session);
            if phase != Phase::Unlocked {
                // A sign-in can't finish into a locked vault.
                platform.cancel_sign_in();
                board.clear(&app);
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

    // Adds an account from a setup link, pasted or scanned.
    let add_link = {
        let (weak, state, refresh) = (app.as_weak(), state.clone(), refresh.clone());
        Rc::new(move |uri: &str| {
            let Some(app) = weak.upgrade() else { return };
            let added = state.borrow_mut().session.add_uri(uri);
            match added {
                Ok(_) => {
                    state.borrow_mut().show_demo = false;
                    app.set_demo(false);
                    app.set_add_error(SharedString::new());
                    app.set_add_text(SharedString::new());
                    refresh(true);
                    if state.borrow().session.backup_need() == BackupNeed::First {
                        // The first account: a backup is required now (the owner's decision).
                        app.set_backup_required(true);
                        app.set_backup_error(SharedString::new());
                        app.set_page(PAGE_BACKUP);
                    } else {
                        app.set_page(PAGE_CODES);
                        show_toast(&app, "Account added");
                    }
                }
                Err(e) => app.set_add_error(e.to_string().into()),
            }
        })
    };

    // A prompt's answer arrives through the mailbox; this finishes the step on the loop.
    let mailbox: Mailbox = Arc::default();
    // Reads for the Suite pages again (set once `read_suite` exists, below).
    let read_again: Rc<RefCell<Option<Rc<ReadSuite>>>> = Rc::default();
    {
        let (weak, state, show_phase, mailbox, platform, add_link, suite, board) = (
            app.as_weak(),
            state.clone(),
            show_phase.clone(),
            mailbox.clone(),
            platform.clone(),
            add_link.clone(),
            suite.clone(),
            board.clone(),
        );
        let read_again = read_again.clone();
        app.on_prompt_done(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(outcome) = mailbox.lock().ok().and_then(|mut m| m.pop_front()) else { return };
            let result = match outcome {
                Outcome::Created(c) => c.and_then(|c| state.borrow_mut().session.finish_setup(c)),
                Outcome::Opened(k) => k.and_then(|k| state.borrow_mut().session.finish_unlock(k)),
                Outcome::Encrypted { file, share } => {
                    return backup_encrypted(&app, &platform, &mailbox, file, share, &state);
                }
                Outcome::Saved(r) => return backup_saved(&app, r, &state),
                Outcome::Picked(f) => return restore_picked(&app, f, &state),
                Outcome::Decrypted(a) => return restore_decrypted(&app, a, &state, &mailbox),
                Outcome::Scanned(Ok(link)) => return add_link(&link),
                Outcome::Scanned(Err(SessionError::Auth(halite_app_platform::AuthError::Cancelled))) => {
                    return;
                }
                Outcome::Scanned(Err(e)) => return app.set_add_error(e.to_string().into()),
                Outcome::SignedIn(r) => return signed_in(&app, r, &state, &suite),
                Outcome::Acted(a) => {
                    if acted(&app, *a, &state, &suite, &board)
                        && let Some(read) = read_again.borrow().clone()
                    {
                        read();
                    }
                    return;
                }
                Outcome::Fetched(f) => {
                    if fetched(&app, *f, &state, &suite, &board)
                        && let Some(read) = read_again.borrow().clone()
                    {
                        read();
                    }
                    return;
                }
            };
            finish(&app, result, &show_phase);
        });
    }

    // Reads what the Suite pages show, unless a read is under way, nobody is signed in, or
    // the job shown has ended.
    let read_suite = {
        let (weak, state, mailbox, suite) = (app.as_weak(), state.clone(), mailbox.clone(), suite.clone());
        Rc::new(move || {
            let Some(session) = state.borrow().session.suite().cloned() else { return };
            let want = {
                let s = state.borrow();
                match &s.want {
                    Want::Job { .. } if s.job_done => return,
                    Want::Job { id, .. } => Want::Job { id: id.clone(), after: s.job_offset },
                    other => other.clone(),
                }
            };
            if std::mem::replace(&mut state.borrow_mut().suite_fetching, true) {
                return;
            }
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            suite.read(session, want, move |f| deliver(&mailbox2, &weak2, Outcome::Fetched(Box::new(f))));
        })
    };

    *read_again.borrow_mut() = Some(read_suite.clone());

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
        let read_suite = read_suite.clone();
        move || {
            refresh(false);
            // The Suite page on screen: read the dashboard every few seconds.
            let due = state.borrow().suite_read_at.is_none_or(|t| t.elapsed() >= SUITE_POLL);
            if due
                && lifecycle.left_at.get().is_none()
                && weak
                    .upgrade()
                    .is_some_and(|a| [PAGE_SUITE, PAGE_PROJECT, PAGE_JOB].contains(&a.get_page()))
            {
                read_suite();
            }
            // Auto-lock: one minute after leaving the app, even while still in the
            // background, so the codes leave memory.
            let due = lifecycle.due(Instant::now());
            if due.lock && state.borrow().session.phase() == Phase::Unlocked {
                state.borrow_mut().session.lock();
                show_phase();
            }
            // Back on a locked vault: ask right away.
            if due.returned && weak.upgrade().is_some_and(|a| a.get_page() == PAGE_LOCKED) {
                unlock();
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
        let add_link = add_link.clone();
        app.on_add_uri(move |uri| add_link(&uri));
    }
    {
        let (state, refresh) = (state.clone(), refresh.clone());
        app.on_demo_toggled(move |on| {
            state.borrow_mut().show_demo = on && DEV_TOOLS;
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
    app.set_can_scan(platform.has_camera());
    {
        let (weak, platform, mailbox) = (app.as_weak(), platform.clone(), mailbox.clone());
        app.on_scan(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_add_error(SharedString::new());
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            platform.scan_qr(Box::new(move |link| {
                let link = link.map(Zeroizing::new).map_err(SessionError::Auth).and_then(|bytes| {
                    std::str::from_utf8(&bytes)
                        .map(|text| Zeroizing::new(text.to_owned()))
                        .map_err(|_| SessionError::Platform("the QR code isn't text".into()))
                });
                deliver(&mailbox2, &weak2, Outcome::Scanned(link));
            }));
        });
    }

    {
        let weak = app.as_weak();
        app.on_open_backup(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_backup_required(false);
            app.set_backup_error(SharedString::new());
            app.set_page(PAGE_BACKUP);
        });
    }
    for share in [false, true] {
        let (weak, state, mailbox) = (app.as_weak(), state.clone(), mailbox.clone());
        let handler = move || {
            let Some(app) = weak.upgrade() else { return };
            let (pass, again) = (app.get_backup_pass().to_string(), app.get_backup_pass2().to_string());
            if pass != again {
                return app.set_backup_error("The two passphrases don't match.".into());
            }
            let accounts = match state.borrow().session.accounts_for_backup() {
                Ok(a) => a,
                Err(e) => return app.set_backup_error(e.to_string().into()),
            };
            app.set_busy(true);
            app.set_backup_error(SharedString::new());
            // Argon2id takes about a second: off the event loop.
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            std::thread::spawn(move || {
                let file = halite_app_core::backup::create(&accounts, &pass).map_err(SessionError::Backup);
                deliver(&mailbox2, &weak2, Outcome::Encrypted { file, share });
            });
        };
        if share {
            app.on_backup_share(handler);
        } else {
            app.on_backup_save(handler);
        }
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_open_restore(move || {
            let Some(app) = weak.upgrade() else { return };
            state.borrow_mut().restore_file = None;
            app.set_restore_file_chosen(false);
            app.set_restore_error(SharedString::new());
            app.set_page(PAGE_RESTORE);
        });
    }
    {
        let (weak, platform, mailbox) = (app.as_weak(), platform.clone(), mailbox.clone());
        app.on_choose_restore_file(move || {
            let Some(app) = weak.upgrade() else { return };
            app.set_restore_error(SharedString::new());
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            platform.open_document(Box::new(move |file| {
                deliver(&mailbox2, &weak2, Outcome::Picked(file.map_err(SessionError::Auth)));
            }));
        });
    }
    {
        let (weak, state, mailbox) = (app.as_weak(), state.clone(), mailbox.clone());
        app.on_restore_now(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(file) = state.borrow().restore_file.clone() else { return };
            let pass = app.get_restore_pass().to_string();
            app.set_busy(true);
            app.set_restore_error(SharedString::new());
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            std::thread::spawn(move || {
                let accounts = halite_app_core::backup::restore(&file, &pass).map_err(SessionError::Backup);
                deliver(&mailbox2, &weak2, Outcome::Decrypted(accounts));
            });
        });
    }

    show_phase();
    // A locked vault at start: ask right away (once the window is up).
    if state.borrow().session.phase() == Phase::Locked {
        Timer::single_shot(Duration::from_millis(300), move || unlock());
    }
    // The Suite pages: the dashboard, a project, a job.
    let show_detail = {
        let (weak, state, read_suite, board) =
            (app.as_weak(), state.clone(), read_suite.clone(), board.clone());
        Rc::new(move |want: Want, page: i32, title: String| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut s = state.borrow_mut();
                s.want = want;
                s.suite_read_at = None;
                s.job_log.clear();
                s.job_offset = 0;
                s.job_done = false;
            }
            if page != PAGE_SUITE {
                board.clear_detail(&app);
                app.set_detail_title(title.into());
                app.set_detail_info("Loading…".into());
            }
            app.set_suite_failed(false);
            app.set_page(page);
            read_suite();
        })
    };
    {
        let show_detail = show_detail.clone();
        app.on_open_suite(move || show_detail(Want::Dashboard, PAGE_SUITE, String::new()));
    }
    {
        let show_detail = show_detail.clone();
        app.on_open_project(move |name| {
            show_detail(Want::Project(name.to_string()), PAGE_PROJECT, name.to_string());
        });
    }
    {
        let (weak, state, show_detail) = (app.as_weak(), state.clone(), show_detail.clone());
        app.on_back_from_job(move || {
            let Some(app) = weak.upgrade() else { return };
            let project = state.borrow().project.as_ref().map(|p| p.project.name.clone());
            match project {
                Some(name) if app.get_job_back() == PAGE_PROJECT => {
                    show_detail(Want::Project(name.clone()), PAGE_PROJECT, name);
                }
                _ => show_detail(Want::Dashboard, PAGE_SUITE, String::new()),
            }
        });
    }
    {
        let show_detail = show_detail.clone();
        app.on_open_job(move |id| {
            show_detail(Want::Job { id: id.to_string(), after: 0 }, PAGE_JOB, format!("Job {id}"));
        });
    }
    {
        let read_suite = read_suite.clone();
        app.on_refresh_suite(move || read_suite());
    }

    // Deploy, roll back, abandon: confirmed with this phone's key behind the system prompt.
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_choose_version(move |version| {
            let Some(app) = weak.upgrade() else { return };
            let s = state.borrow();
            let Some(p) = &s.project else { return };
            let position = |v: &str| p.versions.iter().position(|x| x.version == v);
            let chosen = position(&version);
            let running = p.project.current_version.as_deref().and_then(position);
            // Versions come newest first: one after the running one is older.
            let rollback = matches!((chosen, running), (Some(c), Some(r)) if c > r);
            let major = chosen.is_some_and(|c| p.versions[c].major_from_current);
            app.set_confirm_rollback(rollback);
            app.set_confirm_major(major);
            app.set_confirm_ack(false);
            app.set_confirm_error(SharedString::new());
            app.set_confirm_version(version);
        });
    }
    let act = {
        let (weak, state, mailbox, platform, suite) =
            (app.as_weak(), state.clone(), mailbox.clone(), platform.clone(), suite.clone());
        Rc::new(move |action: halite_app_net::api::Action, title: String| {
            let Some(app) = weak.upgrade() else { return };
            let Some(session) = state.borrow().session.suite().cloned() else { return };
            if app.get_acting() {
                return;
            }
            app.set_acting(true);
            app.set_confirm_error(SharedString::new());
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            suite.act(&platform, session, action, title, move |a| {
                deliver(&mailbox2, &weak2, Outcome::Acted(Box::new(a)));
            });
        })
    };
    {
        let (weak, state, act) = (app.as_weak(), state.clone(), act.clone());
        app.on_confirm_act(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(project) = state.borrow().project.as_ref().map(|p| p.project.name.clone()) else {
                return;
            };
            let version = app.get_confirm_version().to_string();
            let confirm_major = app.get_confirm_major() && app.get_confirm_ack();
            let (action, title) = if app.get_confirm_rollback() {
                (
                    halite_app_net::api::Action::Rollback {
                        project: project.clone(),
                        version: version.clone(),
                        confirm_major,
                    },
                    format!("Roll {project} back to {version}"),
                )
            } else {
                (
                    halite_app_net::api::Action::Deploy {
                        project: project.clone(),
                        version: version.clone(),
                        confirm_major,
                    },
                    format!("Deploy {version} to {project}"),
                )
            };
            act(action, title);
        });
    }
    {
        let (state, act) = (state.clone(), act.clone());
        app.on_abandon_job(move || {
            let Want::Job { id, .. } = state.borrow().want.clone() else { return };
            act(halite_app_net::api::Action::Abandon { job: id.clone() }, format!("Abandon job {id}"));
        });
    }

    // Halite ID: sign in, cancel, sign out (Settings).
    {
        let (weak, state, mailbox, platform, suite) =
            (app.as_weak(), state.clone(), mailbox.clone(), platform.clone(), suite.clone());
        app.on_suite_sign_in(move || {
            let Some(app) = weak.upgrade() else { return };
            if state.borrow().session.phase() != Phase::Unlocked || app.get_suite_state() != SUITE_SIGNED_OUT
            {
                return;
            }
            app.set_suite_error(SharedString::new());
            app.set_suite_state(SUITE_WAITING);
            let (weak2, mailbox2) = (weak.clone(), mailbox.clone());
            suite.sign_in(&platform, move |r| deliver(&mailbox2, &weak2, Outcome::SignedIn(r)));
        });
    }
    {
        let platform = platform.clone();
        app.on_suite_cancel(move || platform.cancel_sign_in());
    }
    {
        let (weak, state, suite, board, platform) =
            (app.as_weak(), state.clone(), suite.clone(), board.clone(), platform.clone());
        app.on_suite_sign_out(move || {
            let Some(app) = weak.upgrade() else { return };
            board.clear(&app);
            suite.forget();
            if let Err(e) = platform.delete_device_key() {
                eprintln!("cannot delete this phone's key: {e}");
            }
            let session = state.borrow().session.suite().cloned();
            match state.borrow_mut().session.set_suite(None) {
                Ok(()) => {
                    if let Some(session) = session {
                        suite.sign_out(session);
                    }
                    app.set_suite_error(SharedString::new());
                }
                Err(e) => app.set_suite_error(e.to_string().into()),
            }
            show_suite(&app, &state.borrow().session);
        });
    }

    Ok(App { window: app, _tick: timer })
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

// Halite ID sign-in states (see ui/app.slint).
const SUITE_SIGNED_OUT: i32 = 0;
const SUITE_WAITING: i32 = 1;
const SUITE_SIGNED_IN: i32 = 2;

/// Shows whether (and as whom) the person is signed in to Halite ID, unless a sign-in is
/// waiting for the browser.
fn show_suite(app: &AppWindow, session: &Session) {
    if app.get_suite_state() == SUITE_WAITING {
        return;
    }
    if let Some(s) = session.suite() {
        app.set_suite_state(SUITE_SIGNED_IN);
        app.set_suite_name(s.name.as_str().into());
        app.set_can_deploy(s.device_key_id.is_some());
    } else {
        app.set_suite_state(SUITE_SIGNED_OUT);
        app.set_suite_name(SharedString::new());
        app.set_can_deploy(false);
    }
}

/// Signing in ended: keep the session (encrypted under the vault's key), or say why not.
fn signed_in(
    app: &AppWindow,
    result: Result<halite_app_net::Session, SignInError>,
    state: &Rc<RefCell<Ui>>,
    suite: &Arc<Suite>,
) {
    app.set_suite_state(SUITE_SIGNED_OUT);
    match result {
        Ok(session) => {
            let kept = state.borrow_mut().session.set_suite(Some(session.clone()));
            if let Err(e) = kept {
                // E.g. the vault locked meanwhile: don't leave a sign-in behind at Halite ID.
                suite.sign_out(session);
                app.set_suite_error(e.to_string().into());
            } else {
                app.set_suite_error(SharedString::new());
                show_toast(app, "Signed in to Halite ID");
            }
        }
        Err(SignInError::Cancelled) => {}
        Err(e) => app.set_suite_error(e.to_string().into()),
    }
    show_suite(app, &state.borrow().session);
}

/// The Suite page's three lists.
#[derive(Clone)]
struct Board {
    servers: Rc<VecModel<SuiteRow>>,
    projects: Rc<VecModel<SuiteRow>>,
    jobs: Rc<VecModel<SuiteRow>>,
    versions: Rc<VecModel<SuiteRow>>,
    history: Rc<VecModel<SuiteRow>>,
}

fn suite_rows(lines: Vec<board::Line>) -> Vec<SuiteRow> {
    lines
        .into_iter()
        .map(|l| SuiteRow {
            title: l.title.into(),
            detail: l.detail.into(),
            tone: l.tone as i32,
            key: l.key.into(),
        })
        .collect()
}

impl Board {
    fn new(app: &AppWindow) -> Self {
        let board = Self {
            servers: Rc::default(),
            projects: Rc::default(),
            jobs: Rc::default(),
            versions: Rc::default(),
            history: Rc::default(),
        };
        app.set_versions(ModelRc::from(board.versions.clone()));
        app.set_history(ModelRc::from(board.history.clone()));
        app.set_servers(ModelRc::from(board.servers.clone()));
        app.set_projects(ModelRc::from(board.projects.clone()));
        app.set_jobs(ModelRc::from(board.jobs.clone()));
        board
    }

    fn show(&self, app: &AppWindow, d: &halite_app_net::Dashboard) {
        let (servers, projects, jobs) = board::lines(d, unix_now());
        self.servers.set_vec(suite_rows(servers));
        self.projects.set_vec(suite_rows(projects));
        self.jobs.set_vec(suite_rows(jobs));
        app.set_suite_loaded(true);
    }

    fn show_project(&self, app: &AppWindow, p: &halite_app_net::ProjectDetail) {
        let (info, versions, history) = board::project_lines(p, unix_now());
        app.set_detail_info(info.into());
        self.versions.set_vec(suite_rows(versions));
        self.history.set_vec(suite_rows(history));
    }

    /// The project and job pages start empty.
    fn clear_detail(&self, app: &AppWindow) {
        self.versions.set_vec(Vec::new());
        self.history.set_vec(Vec::new());
        app.set_detail_title(SharedString::new());
        app.set_detail_info(SharedString::new());
        app.set_job_log(SharedString::new());
        app.set_job_done(false);
        app.set_job_running(false);
        app.set_confirm_version(SharedString::new());
        app.set_confirm_error(SharedString::new());
    }

    /// Nothing from the suite stays on screen (locked or signed out).
    fn clear(&self, app: &AppWindow) {
        for m in [&self.servers, &self.projects, &self.jobs] {
            m.set_vec(Vec::new());
        }
        self.clear_detail(app);
        app.set_suite_loaded(false);
        app.set_suite_failed(false);
        app.set_suite_status(SharedString::new());
    }
}

/// A deploy, rollback or abandon ended. True when the page should be read again now.
fn acted(app: &AppWindow, a: Acted, state: &Rc<RefCell<Ui>>, suite: &Arc<Suite>, board: &Board) -> bool {
    app.set_acting(false);
    if state.borrow().session.phase() != Phase::Unlocked {
        return false;
    }
    let Acted { renewed, result } = a;
    if let Some(next) = renewed
        && let Err(e) = state.borrow_mut().session.set_suite(Some(next))
    {
        eprintln!("cannot keep the renewed sign-in: {e}");
    }
    match result {
        Ok(Some(job)) => {
            // Follow the job just started.
            app.set_confirm_version(SharedString::new());
            app.set_job_back(PAGE_PROJECT);
            app.invoke_open_job(job.into());
            false
        }
        Ok(None) => {
            // Abandoned: read the job's new state.
            state.borrow_mut().suite_read_at = None;
            true
        }
        Err(ActError::Cancelled) => false,
        Err(ActError::Fetch(FetchError::SignedOut)) => {
            let _ = state.borrow_mut().session.set_suite(None);
            suite.forget();
            board.clear(app);
            app.set_suite_error(FetchError::SignedOut.to_string().into());
            show_suite(app, &state.borrow().session);
            false
        }
        Err(e) => {
            if app.get_page() == PAGE_JOB {
                app.set_suite_failed(true);
                app.set_suite_status(e.to_string().into());
            } else {
                app.set_confirm_error(e.to_string().into());
            }
            false
        }
    }
}

/// Whether a read answers what the Suite pages show now (the person may have moved on).
fn still_wanted(asked: &Want, s: &Ui) -> bool {
    match (asked, &s.want) {
        (Want::Dashboard, Want::Dashboard) => true,
        (Want::Project(a), Want::Project(b)) => a == b,
        (Want::Job { id: a, after }, Want::Job { id: b, .. }) => a == b && *after == s.job_offset,
        _ => false,
    }
}

/// A job's state and the next piece of its log.
fn show_job(app: &AppWindow, s: &mut Ui, job: &halite_app_net::api::Job, chunk: &halite_app_net::LogChunk) {
    s.job_log.push_str(&chunk.text);
    if s.job_log.len() > MAX_LOG {
        // Keep the end, cut at a line (or at least a character) boundary.
        let mut cut = s.job_log.len() - MAX_LOG;
        while !s.job_log.is_char_boundary(cut) {
            cut += 1;
        }
        let cut = s.job_log[cut..].find('\n').map_or(cut, |n| cut + n + 1);
        s.job_log.drain(..cut);
    }
    s.job_offset = chunk.offset;
    s.job_done = chunk.done;
    app.set_detail_title(board::job_title(job).into());
    app.set_detail_info(board::job_info(job, unix_now()).into());
    app.set_job_log(s.job_log.as_str().into());
    app.set_job_done(chunk.done);
    app.set_job_running(!chunk.done && matches!(job.state.as_str(), "sent" | "running"));
}

/// A read ended: keep a renewed sign-in, show what was read or why it's old. True when it
/// answered a page no longer shown, so the current one should be read now.
fn fetched(app: &AppWindow, f: Fetched, state: &Rc<RefCell<Ui>>, suite: &Arc<Suite>, board: &Board) -> bool {
    {
        let mut s = state.borrow_mut();
        s.suite_fetching = false;
        s.suite_read_at = Some(Instant::now());
    }
    let Fetched { want, renewed, result } = f;
    if state.borrow().session.phase() != Phase::Unlocked {
        // Locked meanwhile: nothing is shown, and the next unlock reads again.
        return false;
    }
    if let Some(next) = renewed
        && let Err(e) = state.borrow_mut().session.set_suite(Some(next))
    {
        eprintln!("cannot keep the renewed sign-in: {e}");
    }
    if !still_wanted(&want, &state.borrow()) {
        // Another page now: read for it.
        state.borrow_mut().suite_read_at = None;
        return true;
    }
    match result {
        Ok(view) => {
            match view {
                View::Dashboard(d) => board.show(app, &d),
                View::Project(p) => {
                    board.show_project(app, &p);
                    state.borrow_mut().project = Some(p);
                }
                View::Job(job, chunk) => show_job(app, &mut state.borrow_mut(), &job, &chunk),
            }
            app.set_suite_failed(false);
            app.set_suite_status("Up to date".into());
        }
        Err(FetchError::SignedOut) => {
            let _ = state.borrow_mut().session.set_suite(None);
            suite.forget();
            board.clear(app);
            app.set_suite_error(FetchError::SignedOut.to_string().into());
            show_suite(app, &state.borrow().session);
        }
        Err(e) => {
            app.set_suite_failed(true);
            let reason = e.to_string();
            let stop = if reason.ends_with('.') { "" } else { "." };
            let shown = if app.get_suite_loaded() { " Showing the last update." } else { "" };
            app.set_suite_status(format!("Couldn't update: {reason}{stop}{shown}").into());
        }
    }
    false
}

/// A backup file name with today's date (UTC), e.g. `halite-backup-2026-11-29.halb`.
fn backup_file_name() -> String {
    // Civil date from days since the epoch (Howard Hinnant's algorithm).
    let days = i64::try_from(unix_now() / 86_400).unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("halite-backup-{y:04}-{m:02}-{d:02}.halb")
}

/// The backup is encrypted: save it through the file picker, or hand it to the share sheet.
fn backup_encrypted(
    app: &AppWindow,
    platform: &Arc<Platform>,
    mailbox: &Mailbox,
    file: Result<Vec<u8>, SessionError>,
    share: bool,
    state: &Rc<RefCell<Ui>>,
) {
    let file = match file {
        Ok(f) => f,
        Err(e) => {
            app.set_busy(false);
            return app.set_backup_error(e.to_string().into());
        }
    };
    if share {
        app.set_busy(false);
        match platform.share_file(&backup_file_name(), &file) {
            // The share sheet can't tell us where it went; the user chose to share it.
            Ok(()) => backup_saved(app, Ok(()), state),
            Err(e) => app.set_backup_error(format!("Couldn't share the backup: {e}").into()),
        }
    } else {
        let (weak, mailbox) = (app.as_weak(), mailbox.clone());
        platform.save_document(
            &backup_file_name(),
            &file,
            Box::new(move |r| {
                deliver(&mailbox, &weak, Outcome::Saved(r.map(|_| ()).map_err(SessionError::Auth)));
            }),
        );
    }
}

/// The backup was saved (or the share sheet opened): record it and go back to the codes.
fn backup_saved(app: &AppWindow, result: Result<(), SessionError>, state: &Rc<RefCell<Ui>>) {
    app.set_busy(false);
    match result.and_then(|()| state.borrow().session.backup_done()) {
        Ok(()) => {
            app.set_backup_pass(SharedString::new());
            app.set_backup_pass2(SharedString::new());
            app.set_backup_required(false);
            app.set_backup_stale(false);
            app.set_page(PAGE_CODES);
            show_toast(app, "Backup saved");
        }
        Err(SessionError::Auth(halite_app_platform::AuthError::Cancelled)) => {
            app.set_backup_error("Not saved: choose where to keep the backup.".into());
        }
        Err(e) => app.set_backup_error(e.to_string().into()),
    }
}

/// A file was picked for restoring: check it's a backup before asking for the passphrase.
fn restore_picked(app: &AppWindow, file: Result<Vec<u8>, SessionError>, state: &Rc<RefCell<Ui>>) {
    match file.and_then(|f| {
        halite_app_core::backup::parse_header(&f).map(|_| ()).map_err(SessionError::Backup).map(|()| f)
    }) {
        Ok(f) => {
            state.borrow_mut().restore_file = Some(f);
            app.set_restore_file_chosen(true);
            app.set_restore_error(SharedString::new());
        }
        Err(SessionError::Auth(halite_app_platform::AuthError::Cancelled)) => {}
        Err(e) => app.set_restore_error(e.to_string().into()),
    }
}

/// The backup decrypted: replace whatever vault is here (a lost one) with a new vault
/// holding these accounts, behind the setup prompt.
fn restore_decrypted(
    app: &AppWindow,
    accounts: Result<Accounts, SessionError>,
    state: &Rc<RefCell<Ui>>,
    mailbox: &Mailbox,
) {
    let accounts = match accounts {
        Ok(a) => a,
        Err(e) => {
            app.set_busy(false);
            return app.set_restore_error(e.to_string().into());
        }
    };
    let mut s = state.borrow_mut();
    s.restore_file = None;
    if s.session.phase() != Phase::Setup
        && let Err(e) = s.session.start_over()
    {
        app.set_busy(false);
        return app.set_restore_error(e.to_string().into());
    }
    app.set_restore_pass(SharedString::new());
    app.set_restore_file_chosen(false);
    let (weak, mailbox) = (app.as_weak(), mailbox.clone());
    if let Err(e) =
        s.session.begin_restore(accounts, move |created| deliver(&mailbox, &weak, Outcome::Created(created)))
    {
        app.set_busy(false);
        app.set_restore_error(e.to_string().into());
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
    if let Err(e) = run_with(platform, data.join("vault"), &Suite::real(), &lifecycle) {
        eprintln!("the app stopped: {e}");
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    #[test]
    fn a_resume_at_launch_does_not_cancel_the_next_auto_lock() {
        // Android reports a resume at launch, with no pause before it. It must not end the
        // next absence early (found on the first device run: the vault never locked).
        let l = Lifecycle::default();
        let t0 = Instant::now();
        l.back();
        assert_eq!(l.due(t0), Due::default());

        l.left_at_time(t0);
        assert_eq!(l.due(t0 + Duration::from_secs(1)), Due::default(), "still away: nothing yet");
        assert_eq!(l.due(t0 + AUTO_LOCK_AFTER), Due { lock: true, returned: false }, "a minute away: lock");
        l.back();
        assert_eq!(l.due(t0 + AUTO_LOCK_AFTER + Duration::from_secs(5)), Due { lock: true, returned: true });
        assert_eq!(l.due(t0 + AUTO_LOCK_AFTER * 2), Due::default(), "the absence is over");
    }

    #[test]
    fn a_short_absence_does_not_lock() {
        // E.g. the unlock prompt or the file picker: a pause and a resume seconds apart.
        let l = Lifecycle::default();
        let t0 = Instant::now();
        l.left_at_time(t0);
        l.back();
        assert_eq!(l.due(t0 + Duration::from_secs(3)), Due { lock: false, returned: true });
        assert_eq!(l.due(t0 + AUTO_LOCK_AFTER * 3), Due::default());
    }
}
