//! Backup files arrive from outside (the file picker, a share, another device). Header
//! parsing, including the Argon2 cost limits, must never panic and must never accept costs
//! beyond the limits. (It runs before any key derivation, so the fuzzer stays fast.)
#![no_main]
use halite_app_core::backup;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(h) = backup::parse_header(data) {
        assert!(h.m_cost <= 256 * 1024 && h.t_cost <= 10 && h.p_cost <= 4);
        assert_eq!(h.aad.len() + h.nonce.len() + h.body.len(), data.len());
        assert!(h.body.len() >= 16);
    }
});
