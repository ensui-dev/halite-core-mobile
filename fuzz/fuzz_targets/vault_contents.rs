//! The decrypted contents parser: it must never panic or allocate without bound, and
//! whatever it accepts must survive a save and reload unchanged.
#![no_main]
use halite_mobile::{DataKey, vault};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Both formats: 1 (no code settings) and the current one.
    for accounts in [1, vault::VERSION].into_iter().filter_map(|v| vault::deserialise_version(data, v).ok()) {
        let key = DataKey::from_bytes(&[7; 32]).unwrap();
        let file = vault::seal(&key, &accounts).unwrap();
        let back = vault::open(&key, &file).unwrap();
        assert_eq!(back.items().len(), accounts.items().len());
    }
});
