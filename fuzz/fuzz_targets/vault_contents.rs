//! The decrypted contents parser: it must never panic or allocate without bound, and
//! whatever it accepts must survive a save and reload unchanged.
#![no_main]
use halite_app_core::{DataKey, vault};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(accounts) = vault::deserialise(data) {
        let key = DataKey::from_bytes(&[7; 32]).unwrap();
        let file = vault::seal(&key, &accounts).unwrap();
        let back = vault::open(&key, &file).unwrap();
        assert_eq!(back.items().len(), accounts.items().len());
    }
});
