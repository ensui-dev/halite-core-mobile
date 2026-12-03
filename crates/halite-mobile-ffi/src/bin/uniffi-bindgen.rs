//! UniFFI's binding generator: `cargo run -p halite-mobile-ffi --features bindgen --bin
//! uniffi-bindgen -- generate --library <lib> --language kotlin|swift --out-dir <dir>`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
