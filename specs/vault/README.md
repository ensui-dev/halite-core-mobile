# Halite Vault compatibility spec

- `spec.md`: what every Halite Vault implementation must do the same way (backup files, contents,
  setup links, codes, websites, merging).
- `vectors/*.json`: the cases every implementation must pass, `"format": 1`:
  `backup.json`, `otpauth.json`, `totp.json`, `website.json`, `merge.json`. Bytes are base64
  (`…Base64`) or lower-case hex (`…Hex`).

**Source of truth:** halite-common `specs/vault/`. Each implementation keeps a pinned copy and
runs every case in its tests:
- halite-mobile-core checks its copy in `crates/halite-mobile/src/vectors.rs` (`cargo test -p
  halite-mobile vectors`); a mismatch fails its CI;
- the web Vault runs the same files in its own test suite.

**Changing the contract:** change `spec.md`, regenerate the vectors from the core with
`HALITE_WRITE_VECTORS=1 cargo test -p halite-mobile vectors` (backups get new random salts, so
only regenerate on purpose and review the diff), commit both here, then update every pinned copy.
A change that could make implementations disagree raises the spec version and `"format"`.
