//! Halite app, Phase 0 prototype with Tauri: the native core. It holds the accounts
//! (`halite-app-core`) and answers the WebView's commands; the page only ever receives
//! codes, never secrets. Copying uses Tauri's official clipboard plugin, from Rust.

// Tauri commands take owned arguments: the macro deserialises the call into them.
#![allow(clippy::needless_pass_by_value)]

use std::sync::Mutex;

use halite_app_core::{Accounts, unix_now};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

/// Measurement builds (`HALITE_PROTO_DEMO=1` at build time) open on the 200 demo accounts.
const START_WITH_DEMO: bool = option_env!("HALITE_PROTO_DEMO").is_some();

struct Inner {
    accounts: Accounts,
    demo: Accounts,
    show_demo: bool,
}

impl Inner {
    fn shown(&self) -> &Accounts {
        if self.show_demo { &self.demo } else { &self.accounts }
    }
}

struct AppState(Mutex<Inner>);

/// One row as the page shows it.
#[derive(Serialize)]
struct Row {
    id: u64,
    title: String,
    account: String,
    code: String,
}

/// The current codes and whether the demo list is shown.
#[derive(Serialize)]
struct Codes {
    rows: Vec<Row>,
    demo: bool,
}

#[tauri::command]
fn codes(state: State<'_, AppState>) -> Codes {
    let s = state.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = unix_now();
    let rows = s
        .shown()
        .items()
        .iter()
        .map(|a| Row { id: a.id, title: a.title().to_owned(), account: a.account.clone(), code: a.code_at(now).display })
        .collect();
    Codes { rows, demo: s.show_demo }
}

#[tauri::command]
fn add_uri(uri: String, state: State<'_, AppState>) -> Result<(), String> {
    let mut s = state.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    s.accounts.add_uri(&uri).map_err(|e| e.to_string())?;
    s.show_demo = false;
    Ok(())
}

#[tauri::command]
fn set_demo(on: bool, state: State<'_, AppState>) {
    state.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).show_demo = on;
}

#[tauri::command]
fn copy_code(id: u64, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let digits = {
        let s = state.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let account = s.shown().items().iter().find(|a| a.id == id).ok_or("that account is gone")?;
        account.code_at(unix_now()).digits
    };
    // write_secret: flagged sensitive on Android (no preview), not synced on iOS.
    app.clipboard().write_secret(digits).map_err(|e| e.to_string())
}

/// Starts the app (desktop and mobile).
///
/// # Panics
/// When Tauri can't start (a broken build).
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(AppState(Mutex::new(Inner { accounts: Accounts::default(), demo: Accounts::demo(200), show_demo: START_WITH_DEMO })))
        .invoke_handler(tauri::generate_handler![codes, add_uri, set_demo, copy_code])
        .run(tauri::generate_context!())
        .expect("Tauri starts");
}
