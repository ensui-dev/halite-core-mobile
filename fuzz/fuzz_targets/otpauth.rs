//! otpauth:// links come from QR codes and pasted text: parsing must never panic.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = halite_app_core::otpauth::parse(text);
    }
});
