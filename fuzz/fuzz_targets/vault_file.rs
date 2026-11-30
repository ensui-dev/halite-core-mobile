//! Whole vault files (header, nonce, ciphertext): opening must never panic, whatever the
//! bytes. Without the key nothing but the header checks is reachable, which is the point.
#![no_main]
use halite_app_core::{DataKey, vault};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let key = DataKey::from_bytes(&[7; 32]).unwrap();
    let _ = vault::open(&key, data);
});
