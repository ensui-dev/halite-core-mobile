//! Desktop entry point (mobile uses the library's entry point).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    halite_proto_tauri_lib::run();
}
