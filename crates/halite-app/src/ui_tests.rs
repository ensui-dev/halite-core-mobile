//! UI tests: the real window and wiring on Slint's headless testing backend, driven the way
//! a screen reader drives it (find a control by its accessible label, invoke its default
//! action, set a field's value). The desktop platform stand-in answers the system prompts
//! at once; the backup's Argon2id runs on its thread as in the app.
//!
//! There is no event loop here, so `invoke_from_event_loop` does nothing: the tests call
//! `prompt-done` themselves (see [`settle`]), which is what the event loop would do.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use std::sync::Arc;

use halite_app_net::fake::{self, FakeSuite};
use halite_app_platform::Platform;
use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use slint::ComponentHandle;

use super::{
    App, AppWindow, Lifecycle, PAGE_BACKUP, PAGE_CODES, PAGE_EDIT, PAGE_KEY_LOST, PAGE_LOCKED, PAGE_RESTORE,
    PAGE_SETUP, SUITE_SIGNED_IN, SUITE_SIGNED_OUT, Suite, build,
};

const GITHUB: &str = "otpauth://totp/GitHub:me@example.net?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";
const FORGE: &str = "otpauth://totp/Forge:ops@example.net?secret=KRSXG5CTMVRXEZLU&issuer=Forge";
const PASSPHRASE: &str = "correct horse battery staple";

/// The testing backend, once per test thread.
fn init() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if !DONE.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
}

/// The app on a vault in `dir`, as if just launched, with its own fake Halite ID.
fn launch(dir: &Path) -> App {
    launch_with(dir, &Arc::new(FakeSuite::new()))
}

/// The app on a vault in `dir`, signing in to `identity`.
fn launch_with(dir: &Path, identity: &Arc<FakeSuite>) -> App {
    init();
    let browser = identity.clone();
    let platform =
        Platform::desktop_persistent(dir.join("keystore")).with_browser(move |url| browser.authorize(url));
    let app = build(
        platform,
        dir.join("vault"),
        &Suite::new(identity.clone(), fake::config()),
        &Rc::new(Lifecycle::default()),
    )
    .expect("the window builds");
    app.window.window().set_size(slint::LogicalSize::new(400.0, 800.0));
    app.window.show().expect("the window shows");
    app
}

/// Every non-empty accessible label on screen.
fn labels(app: &AppWindow) -> Vec<String> {
    app.root_element()
        .query_descendants()
        .find_all()
        .into_iter()
        .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
        .filter(|l| !l.is_empty())
        .collect()
}

fn find(app: &AppWindow, role: AccessibleRole, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(app, label)
        .find(|e| e.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("no {role:?} labelled {label:?} on screen; labels: {:?}", labels(app)))
}

/// Taps a button, as TalkBack's double tap does.
fn tap(app: &AppWindow, label: &str) {
    find(app, AccessibleRole::Button, label).invoke_accessible_default_action();
}

/// Types into a field, as a screen reader sets a value.
fn type_into(app: &AppWindow, label: &str, text: &str) {
    find(app, AccessibleRole::TextInput, label).set_accessible_value(text);
}

/// Hands answers waiting in the mailbox to the UI (the event loop's job) until `done`.
fn settle(app: &AppWindow, done: impl Fn(&AppWindow) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        app.invoke_prompt_done();
        if done(app) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the UI didn't settle; page {}, labels: {:?}",
            app.get_page(),
            labels(app)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn on_page(page: i32) -> impl Fn(&AppWindow) -> bool {
    move |app| app.get_page() == page
}

fn has_label_starting(app: &AppWindow, prefix: &str) -> bool {
    labels(app).iter().any(|l| l.starts_with(prefix))
}

/// First start to an unlocked vault with GitHub in it and the required backup saved.
fn set_up_with_backup(dir: &Path) -> App {
    set_up_with_backup_on(dir, &Arc::new(FakeSuite::new()))
}

fn set_up_with_backup_on(dir: &Path, identity: &Arc<FakeSuite>) -> App {
    let app = launch_with(dir, identity);
    let w = &app.window;
    assert_eq!(w.get_page(), PAGE_SETUP);
    tap(w, "Create my vault");
    settle(w, on_page(PAGE_CODES));
    tap(w, "Add an account");
    type_into(w, "Setup link", GITHUB);
    tap(w, "Add account");
    assert_eq!(w.get_page(), PAGE_BACKUP);
    type_into(w, "Backup passphrase", PASSPHRASE);
    type_into(w, "Backup passphrase again", PASSPHRASE);
    tap(w, "Save to a file");
    settle(w, on_page(PAGE_CODES));
    app
}

#[test]
fn first_start_creates_the_vault_and_requires_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let app = launch(dir.path());
    let w = &app.window;

    assert_eq!(w.get_page(), PAGE_SETUP);
    let on_setup = labels(w);
    assert!(on_setup.iter().any(|l| l == "Restore a backup"), "{on_setup:?}");

    tap(w, "Create my vault");
    settle(w, on_page(PAGE_CODES));
    assert!(labels(w).iter().any(|l| l == "No accounts yet"));

    tap(w, "Add an account");
    type_into(w, "Setup link", GITHUB);
    tap(w, "Add account");

    // The first account: the backup page, and no way around it.
    assert_eq!(w.get_page(), PAGE_BACKUP);
    assert!(w.get_backup_required());
    assert!(!labels(w).iter().any(|l| l == "Cancel"), "a required backup can't be cancelled");

    type_into(w, "Backup passphrase", PASSPHRASE);
    type_into(w, "Backup passphrase again", "something else entirely");
    tap(w, "Save to a file");
    assert_eq!(w.get_backup_error(), "The two passphrases don't match.");
    assert_eq!(w.get_page(), PAGE_BACKUP);

    type_into(w, "Backup passphrase again", PASSPHRASE);
    tap(w, "Save to a file");
    settle(w, on_page(PAGE_CODES));

    assert!(has_label_starting(w, "GitHub, me@example.net, code "), "{:?}", labels(w));
    assert_eq!(w.get_backup_pass(), "", "the passphrase leaves the screen");
    let saved: Vec<_> = std::fs::read_dir(dir.path().join("backups")).unwrap().collect();
    assert_eq!(saved.len(), 1, "one backup file");
}

#[test]
fn locking_hides_the_accounts_and_unlocking_brings_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let app = set_up_with_backup(dir.path());
    let w = &app.window;

    tap(w, "Lock");
    assert_eq!(w.get_page(), PAGE_LOCKED);
    assert!(!labels(w).iter().any(|l| l.contains("GitHub")), "nothing about the accounts behind the lock");

    tap(w, "Unlock");
    settle(w, on_page(PAGE_CODES));
    assert!(has_label_starting(w, "GitHub, me@example.net, code "));

    // A restart opens on the lock screen, and the vault from disk.
    drop(app);
    let app = launch(dir.path());
    let w = &app.window;
    assert_eq!(w.get_page(), PAGE_LOCKED);
    tap(w, "Unlock");
    settle(w, on_page(PAGE_CODES));
    assert!(has_label_starting(w, "GitHub, me@example.net, code "));
}

#[test]
fn a_lost_key_is_recovered_from_the_backup() {
    let dir = tempfile::tempdir().unwrap();
    drop(set_up_with_backup(dir.path()));

    // The key is gone (as after a new fingerprint): the vault can't open.
    std::fs::remove_file(dir.path().join("keystore")).unwrap();
    let app = launch(dir.path());
    let w = &app.window;
    tap(w, "Unlock");
    settle(w, on_page(PAGE_KEY_LOST));

    tap(w, "Restore a backup");
    assert_eq!(w.get_page(), PAGE_RESTORE);
    tap(w, "Choose backup file");
    settle(w, AppWindow::get_restore_file_chosen);

    type_into(w, "Backup passphrase", "not the passphrase");
    tap(w, "Restore");
    settle(w, |w| !w.get_restore_error().is_empty());
    assert_eq!(w.get_page(), PAGE_RESTORE, "a wrong passphrase stays on the page");

    type_into(w, "Backup passphrase", PASSPHRASE);
    tap(w, "Restore");
    settle(w, on_page(PAGE_CODES));
    assert!(has_label_starting(w, "GitHub, me@example.net, code "), "{:?}", labels(w));
}

#[test]
fn search_edit_and_the_stale_backup_banner() {
    let dir = tempfile::tempdir().unwrap();
    let app = set_up_with_backup(dir.path());
    let w = &app.window;
    assert!(!w.get_backup_stale());

    // A second account: no forced backup now, but the banner says one is due.
    tap(w, "Add");
    assert!(
        !labels(w).iter().any(|l| l == "Scan a QR code"),
        "no camera on the desktop stand-in, so no scan button"
    );
    type_into(w, "Setup link", FORGE);
    tap(w, "Add account");
    assert_eq!(w.get_page(), PAGE_CODES);
    assert!(w.get_backup_stale());
    assert!(labels(w).iter().any(|l| l == "Some accounts aren't in your backup yet."));

    type_into(w, "Search accounts", "forge");
    assert!(has_label_starting(w, "Forge, ops@example.net, code "));
    assert!(!has_label_starting(w, "GitHub"), "the search filters: {:?}", labels(w));
    type_into(w, "Search accounts", "");

    tap(w, "Edit");
    tap(w, "Edit GitHub, me@example.net");
    assert_eq!(w.get_page(), PAGE_EDIT);
    type_into(w, "Service", "GitHub Work");
    tap(w, "Save");
    assert_eq!(w.get_page(), PAGE_CODES);
    tap(w, "Done");
    assert!(has_label_starting(w, "GitHub Work, me@example.net, code "), "{:?}", labels(w));
}

#[test]
fn every_button_on_the_main_screens_has_a_label() {
    let dir = tempfile::tempdir().unwrap();
    let app = launch(dir.path());
    let w = &app.window;
    let unlabelled = |w: &AppWindow| -> usize {
        w.root_element()
            .query_descendants()
            .match_accessible_role(AccessibleRole::Button)
            .find_all()
            .iter()
            .filter(|b| b.accessible_label().is_none_or(|l| l.is_empty()))
            .count()
    };
    assert_eq!(unlabelled(w), 0, "setup");
    tap(w, "Create my vault");
    settle(w, on_page(PAGE_CODES));
    assert_eq!(unlabelled(w), 0, "codes");
    tap(w, "Settings");
    assert_eq!(unlabelled(w), 0, "settings");
}

#[test]
fn signing_in_to_halite_id_is_kept_encrypted_and_signing_out_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = set_up_with_backup_on(dir.path(), &identity);
    let w = &app.window;

    tap(w, "Settings");
    assert!(labels(w).iter().any(|l| l == "Sign in to see your servers, projects and deploys."));
    tap(w, "Sign in");
    settle(w, |w| w.get_suite_state() == SUITE_SIGNED_IN);
    assert!(labels(w).iter().any(|l| l == "Signed in as owner."), "{:?}", labels(w));
    assert_eq!(identity.device_key_count(), 1, "this phone's key is registered");
    assert!(dir.path().join("keystore.device-key").exists());
    let file = std::fs::read(dir.path().join("vault/signin.hal")).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("hrt_"), "the tokens are encrypted");

    // Locked and restarted: still signed in once unlocked, and nothing shows while locked.
    drop(app);
    let app = launch_with(dir.path(), &identity);
    let w = &app.window;
    assert_eq!(w.get_suite_name(), "");
    tap(w, "Unlock");
    settle(w, on_page(PAGE_CODES));
    assert_eq!(w.get_suite_state(), SUITE_SIGNED_IN);
    assert_eq!(w.get_suite_name(), "owner");

    tap(w, "Settings");
    tap(w, "Sign out");
    assert_eq!(w.get_suite_state(), SUITE_SIGNED_OUT);
    assert!(!dir.path().join("vault/signin.hal").exists(), "the tokens are gone");
    assert!(!dir.path().join("keystore.device-key").exists(), "the phone's key is deleted");
    let deadline = Instant::now() + Duration::from_secs(10);
    while identity.revoked_count() == 0 || identity.device_key_count() != 0 {
        assert!(Instant::now() < deadline, "Halite ID was never told");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_declined_sign_in_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = set_up_with_backup_on(dir.path(), &identity);
    let w = &app.window;
    identity.deny_next();
    tap(w, "Settings");
    tap(w, "Sign in");
    settle(w, |w| !w.get_suite_error().is_empty());
    assert_eq!(w.get_suite_state(), SUITE_SIGNED_OUT);
    assert!(w.get_suite_error().contains("You declined."), "{}", w.get_suite_error());
    assert!(labels(w).iter().any(|l| l == "Sign in"), "can try again");
}

#[test]
fn a_restored_vault_starts_signed_out() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = set_up_with_backup_on(dir.path(), &identity);
    tap(&app.window, "Settings");
    tap(&app.window, "Sign in");
    settle(&app.window, |w| w.get_suite_state() == SUITE_SIGNED_IN);
    drop(app);

    // New fingerprint: the key is gone; restoring makes a new key, so the old sign-in can't open.
    std::fs::remove_file(dir.path().join("keystore")).unwrap();
    let app = launch_with(dir.path(), &identity);
    let w = &app.window;
    tap(w, "Unlock");
    settle(w, on_page(PAGE_KEY_LOST));
    tap(w, "Restore a backup");
    tap(w, "Choose backup file");
    settle(w, AppWindow::get_restore_file_chosen);
    type_into(w, "Backup passphrase", PASSPHRASE);
    tap(w, "Restore");
    settle(w, on_page(PAGE_CODES));
    assert_eq!(w.get_suite_state(), SUITE_SIGNED_OUT);
    assert!(!dir.path().join("vault/signin.hal").exists());
}

/// Set up, sign in, and open the Suite page with the dashboard read.
fn on_suite(dir: &Path, identity: &Arc<FakeSuite>) -> App {
    let app = set_up_with_backup_on(dir, identity);
    let w = &app.window;
    tap(w, "Settings");
    tap(w, "Sign in");
    settle(w, |w| w.get_suite_state() == SUITE_SIGNED_IN);
    tap(w, "Done");
    tap(w, "Suite");
    settle(w, AppWindow::get_suite_loaded);
    app
}

#[test]
fn the_suite_page_shows_servers_projects_and_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = on_suite(dir.path(), &identity);
    let w = &app.window;
    assert_eq!(w.get_page(), super::PAGE_SUITE);
    let shown = labels(w);
    for expected in [
        "Servers",
        "hetzner-vc, Online, agent 1.1.0",
        "vclubroom, Version 1.4.2 on hetzner-vc, last deploy succeeded 1 h ago",
        "halite-cicd, Not deployed on ovh-1",
        "vclubroom: Rollback to 1.4.1, Failed, by owner, yesterday",
        "Up to date",
    ] {
        assert!(shown.iter().any(|l| l == expected), "{expected:?} not in {shown:?}");
    }

    identity.set_server_online("hetzner-vc", false);
    tap(w, "Refresh");
    settle(w, |w| has_label_starting(w, "hetzner-vc, Offline"));

    // Back to the codes and locking: nothing from the suite stays on screen.
    tap(w, "Codes");
    assert_eq!(w.get_page(), PAGE_CODES);
    tap(w, "Lock");
    assert!(!w.get_suite_loaded());
    assert!(!labels(w).iter().any(|l| l.contains("hetzner")));
}

#[test]
fn an_expired_token_is_renewed_and_a_revoked_sign_in_signs_out() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = on_suite(dir.path(), &identity);
    let w = &app.window;
    let before = std::fs::read(dir.path().join("vault/signin.hal")).unwrap();

    // CI/CD refuses the access token: the app renews it, reads again, and keeps the new
    // refresh token (Halite ID rotated it).
    identity.expire_access_tokens();
    tap(w, "Refresh");
    settle(w, |w| {
        std::fs::read(dir.path().join("vault/signin.hal")).unwrap() != before && !w.get_suite_failed()
    });
    assert!(labels(w).iter().any(|l| l == "Up to date"), "{:?}", labels(w));

    // An admin ends the sign-in: the next read signs out.
    identity.revoke_everything();
    identity.expire_access_tokens();
    tap(w, "Refresh");
    settle(w, |w| w.get_suite_state() == SUITE_SIGNED_OUT);
    assert!(!w.get_suite_loaded());
    assert!(labels(w).iter().any(|l| l == "Open Settings"));
    assert!(!dir.path().join("vault/signin.hal").exists());
}

#[test]
fn a_project_and_a_running_job_open_and_the_log_follows() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = on_suite(dir.path(), &identity);
    let w = &app.window;

    tap(w, "vclubroom, Version 1.4.2 on hetzner-vc, last deploy succeeded 1 h ago");
    assert_eq!(w.get_page(), super::PAGE_PROJECT);
    settle(w, |w| has_label_starting(w, "2.0.0, "));
    let shown = labels(w);
    for expected in
        ["2.0.0, Published 10 min ago, a major update", "1.4.2, Published 2 h ago, running now", "History"]
    {
        assert!(shown.iter().any(|l| l == expected), "{expected:?} not in {shown:?}");
    }
    tap(w, "Back");
    assert_eq!(w.get_page(), super::PAGE_SUITE);

    // The running job: its log so far, then the rest once it ends.
    tap(w, "halite-id: Deploy 0.3.0, Running, by owner, just now");
    assert_eq!(w.get_page(), super::PAGE_JOB);
    settle(w, |w| w.get_job_log().contains("starting"));
    assert!(!w.get_job_done());
    assert!(w.get_detail_info().starts_with("Running, started by owner"));
    identity.finish_job("43", "succeeded", "healthy\n");
    tap_refresh_by_reading(w);
    settle(w, AppWindow::get_job_done);
    assert!(w.get_job_log().ends_with("starting\nhealthy\n"), "{}", w.get_job_log());
    assert!(w.get_detail_info().starts_with("Succeeded"), "{}", w.get_detail_info());

    tap(w, "Back");
    assert_eq!(w.get_page(), super::PAGE_SUITE);
    tap(w, "Codes");
    tap(w, "Lock");
    assert_eq!(w.get_job_log(), "", "nothing from the suite behind the lock");
}

/// Without an event loop the 5-second timer doesn't fire: read now, as it would.
fn tap_refresh_by_reading(w: &AppWindow) {
    w.invoke_refresh_suite();
}

#[test]
fn deploying_needs_confirming_and_follows_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let identity = Arc::new(FakeSuite::new());
    let app = on_suite(dir.path(), &identity);
    let w = &app.window;
    assert!(w.get_can_deploy(), "signing in registered this phone's key");

    tap(w, "vclubroom, Version 1.4.2 on hetzner-vc, last deploy succeeded 1 h ago");
    settle(w, |w| has_label_starting(w, "2.0.0, "));
    assert!(labels(w).iter().any(|l| l == "Versions (tap one to deploy it)"));

    // A major update: Deploy stays off until the person confirms they understand.
    tap(w, "2.0.0, Published 10 min ago, a major update");
    assert!(labels(w).iter().any(|l| l == "Deploy 2.0.0 to vclubroom?"), "{:?}", labels(w));
    let deploy = find(w, AccessibleRole::Button, "Deploy");
    assert_eq!(deploy.accessible_enabled(), Some(false));
    find(w, AccessibleRole::Switch, "I understand the major version changes")
        .invoke_accessible_default_action();
    assert!(w.get_confirm_ack());
    tap(w, "Deploy");

    // Confirmed with the phone's key (the desktop stand-in signs at once): the job opens.
    settle(w, on_page(super::PAGE_JOB));
    settle(w, |w| w.get_detail_title() == "vclubroom: Deploy 2.0.0");
    settle(w, AppWindow::get_job_running);
    tap(w, "Abandon");
    settle(w, AppWindow::get_job_done);
    assert!(w.get_detail_info().starts_with("Abandoned"), "{}", w.get_detail_info());

    // An older version is a rollback.
    tap(w, "Back");
    settle(w, |w| has_label_starting(w, "1.4.1, "));
    tap(w, "1.4.1, Published 2 days ago");
    assert!(labels(w).iter().any(|l| l == "Roll vclubroom back to 1.4.1?"), "{:?}", labels(w));
    tap(w, "Roll back");
    settle(w, |w| w.get_detail_title() == "vclubroom: Rollback to 1.4.1");
}
