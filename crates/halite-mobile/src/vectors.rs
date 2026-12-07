//! Compatibility vectors for Halite Vault (`specs/vault/`): what any implementation (the phone
//! apps through this crate, the web Vault in TypeScript) must produce for the same inputs.
//!
//! Two modes, both run as tests:
//! - **check** (the default): reads the pinned vectors in `specs/vault/vectors/` and checks this
//!   crate against every case, so CI fails if the implementation and the contract drift apart;
//! - **write**: `HALITE_WRITE_VECTORS=1 cargo test -p halite-mobile vectors` regenerates them
//!   from this implementation. Backups get fresh random salts and nonces each time, so only
//!   regenerate when the contract changes, and review the diff.
//!
//! Bytes are base64 (standard, padded) or hex as each file says; text is UTF-8.

use std::fmt::Write as _;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::accounts::{Account, Accounts, AddError};
use crate::backup::{self, BackupError};
use crate::otpauth::{self, Algorithm, CodeSettings, OtpAuth, ParseError};
use crate::{vault, website};

/// The vectors' own format.
const FORMAT: u64 = 1;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../specs/vault/vectors")
}

fn writing() -> bool {
    std::env::var_os("HALITE_WRITE_VECTORS").is_some()
}

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::with_capacity(b.len() * 2), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn algorithm_name(a: Algorithm) -> &'static str {
    match a {
        Algorithm::Sha1 => "SHA1",
        Algorithm::Sha256 => "SHA256",
        Algorithm::Sha512 => "SHA512",
    }
}

fn algorithm_from(s: &str) -> Algorithm {
    match s {
        "SHA1" => Algorithm::Sha1,
        "SHA256" => Algorithm::Sha256,
        "SHA512" => Algorithm::Sha512,
        _ => panic!("unknown algorithm {s}"),
    }
}

/// Writes or checks one file: in write mode, `make()` is saved; in check mode, `check(pinned)`
/// runs every pinned case against this implementation.
fn run(name: &str, make: impl FnOnce() -> Value, check: impl FnOnce(&Value)) {
    let path = dir().join(name);
    if writing() {
        std::fs::create_dir_all(dir()).unwrap();
        let mut text = serde_json::to_string_pretty(&make()).unwrap();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    }
    let pinned: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(pinned["format"], FORMAT, "{name}: vectors format");
    check(&pinned);
}

// ---------------------------------------------------------------------------------------------
// Accounts as the vectors write them

fn account_json(a: &Account) -> Value {
    json!({
        "issuer": a.issuer,
        "account": a.account,
        "secretHex": hex(a.secret()),
        "algorithm": algorithm_name(a.settings.algorithm),
        "digits": a.settings.digits,
        "period": a.settings.period,
        "website": a.website,
    })
}

fn accounts_json(list: &Accounts) -> Value {
    Value::Array(list.items().iter().map(account_json).collect())
}

fn accounts_from(v: &Value) -> Accounts {
    let mut list = Accounts::default();
    for a in v.as_array().unwrap() {
        let s = |k: &str| a[k].as_str().unwrap().to_owned();
        let n = |k: &str| u8::try_from(a[k].as_u64().unwrap()).unwrap();
        list.insert(
            OtpAuth {
                issuer: s("issuer"),
                account: s("account"),
                secret: Zeroizing::new(unhex(&s("secretHex"))),
                settings: CodeSettings {
                    algorithm: algorithm_from(&s("algorithm")),
                    digits: n("digits"),
                    period: n("period"),
                },
            },
            s("website"),
        )
        .unwrap();
    }
    list
}

fn sample() -> Accounts {
    accounts_from(&json!([
        { "issuer": "GitHub", "account": "octo@example.com", "secretHex": "48656c6c6f21deadbeef48656c6c6f21deadbeef",
          "algorithm": "SHA1", "digits": 6, "period": 30, "website": "github.com" },
        { "issuer": "", "account": "jane", "secretHex": "3132333435363738393031323334353637383930",
          "algorithm": "SHA256", "digits": 8, "period": 60, "website": "" },
        { "issuer": "Bücher Laden", "account": "zoë@例え.テスト", "secretHex": "0102030405060708090a0b0c0d0e0f10111213141516171819",
          "algorithm": "SHA512", "digits": 6, "period": 30, "website": "xn--bcher-kva.example" },
    ]))
}

// ---------------------------------------------------------------------------------------------
// backup.json: .halb files to open, contents to serialise, passphrases to accept

fn backup_error_code(e: &BackupError) -> &'static str {
    match e {
        BackupError::WeakPassphrase => "weak_passphrase",
        BackupError::NotABackup => "not_a_backup",
        BackupError::UnsupportedVersion(_) => "unsupported_version",
        BackupError::WrongPassphraseOrDamaged => "wrong_passphrase",
        BackupError::BadParameters | BackupError::Malformed => "damaged",
        BackupError::Random => "random",
    }
}

/// Contents in an older format, written by hand (this crate only writes the current one).
fn contents_v(list: &Accounts, version: u8) -> Vec<u8> {
    let mut out = u32::try_from(list.items().len()).unwrap().to_le_bytes().to_vec();
    let put = |out: &mut Vec<u8>, b: &[u8]| {
        out.extend_from_slice(&u16::try_from(b.len()).unwrap().to_le_bytes());
        out.extend_from_slice(b);
    };
    for a in list.items() {
        put(&mut out, a.issuer.as_bytes());
        put(&mut out, a.account.as_bytes());
        put(&mut out, a.secret());
        if version >= 2 {
            let alg = match a.settings.algorithm {
                Algorithm::Sha1 => 0,
                Algorithm::Sha256 => 1,
                Algorithm::Sha512 => 2,
            };
            out.extend_from_slice(&[alg, a.settings.digits, a.settings.period]);
        }
        if version >= 3 {
            put(&mut out, a.website.as_bytes());
        }
    }
    out
}

// Fast Argon2id parameters for most vectors (any implementation must honour the file's own),
// and one file at the real cost.
const FAST: (u32, u32, u32) = (256, 1, 1);
const PASS: &str = "correct horse battery staple";

fn seal_raw(contents: Vec<u8>, version: u8, pass: &str, (m, t, p): (u32, u32, u32)) -> Vec<u8> {
    backup::seal_for_vectors(Zeroizing::new(contents), version, pass, m, t, p).unwrap()
}

// One case table, read top to bottom; splitting it would only scatter the cases.
#[allow(clippy::too_many_lines)]
fn make_backup() -> Value {
    let list = sample();
    let v1_list = accounts_from(&json!([
        { "issuer": "Old", "account": "first@example.net", "secretHex": "48656c6c6f21deadbeef",
          "algorithm": "SHA1", "digits": 6, "period": 30, "website": "" }
    ]));
    let v3 = vault::serialise(&list).unwrap().to_vec();
    let good = seal_raw(v3.clone(), 3, PASS, FAST);
    let mut opens = vec![
        json!({ "name": "format 3, the real cost (64 MiB, 3 passes)", "fileBase64": B64.encode(backup::create(&list, PASS).unwrap()),
                "passphrase": PASS, "accounts": accounts_json(&list) }),
        json!({ "name": "format 3, fast parameters", "fileBase64": B64.encode(&good),
                "passphrase": PASS, "accounts": accounts_json(&list) }),
        json!({ "name": "format 2: no websites", "fileBase64": B64.encode(seal_raw(contents_v(&list, 2), 2, PASS, FAST)),
                "passphrase": PASS,
                "accounts": accounts_json(&{ let mut l = Accounts::default(); for a in list.items() {
                    l.insert(OtpAuth { issuer: a.issuer.clone(), account: a.account.clone(), secret: Zeroizing::new(a.secret().to_vec()), settings: a.settings }, String::new()).unwrap(); } l }) }),
        json!({ "name": "format 1: no code settings (SHA1, 6 digits, 30 s)", "fileBase64": B64.encode(seal_raw(contents_v(&v1_list, 1), 1, PASS, FAST)),
                "passphrase": PASS, "accounts": accounts_json(&v1_list) }),
        json!({ "name": "a passphrase in UTF-8, not normalised", "fileBase64": B64.encode(seal_raw(v3.clone(), 3, "pässwörd über alles", FAST)),
                "passphrase": "pässwörd über alles", "accounts": accounts_json(&list) }),
        json!({ "name": "no accounts", "fileBase64": B64.encode(seal_raw(0u32.to_le_bytes().to_vec(), 3, PASS, FAST)),
                "passphrase": PASS, "accounts": [] }),
    ];
    let mut fail = |name: &str, file: Vec<u8>, pass: &str, error: &str| {
        opens.push(
            json!({ "name": name, "fileBase64": B64.encode(file), "passphrase": pass, "error": error }),
        );
    };
    fail("wrong passphrase", good.clone(), "wrong horse battery staple", "wrong_passphrase");
    fail(
        "the passphrase in another Unicode form (NFD) doesn't open it",
        seal_raw(v3.clone(), 3, "p\u{e4}ss phrase caf\u{e9}", FAST),
        "pa\u{308}ss phrase cafe\u{301}",
        "wrong_passphrase",
    );
    let mut flipped = good.clone();
    let end = flipped.len() - 1;
    flipped[end] ^= 1;
    fail("a changed ciphertext byte", flipped, PASS, "wrong_passphrase");
    let mut aad = good.clone();
    aad[30] ^= 1; // inside the salt: authenticated, so it fails like a wrong passphrase
    fail("a changed salt byte (authenticated header)", aad, PASS, "wrong_passphrase");
    let mut reserved = good.clone();
    reserved[5] = 1;
    fail("reserved header bytes not zero", reserved, PASS, "wrong_passphrase");
    fail("too short to hold a nonce and tag", good[..40].to_vec(), PASS, "wrong_passphrase");
    fail("not a backup at all", b"PK\x03\x04 a zip file".to_vec(), PASS, "not_a_backup");
    fail("a vault file, not a backup", b"HALV\x03\x00\x00\x00".to_vec(), PASS, "not_a_backup");
    fail("empty", Vec::new(), PASS, "not_a_backup");
    let mut newer = good.clone();
    newer[4] = 4;
    fail("format 4, newer than this reader", newer, PASS, "unsupported_version");
    let mut zero = good.clone();
    zero[4] = 0;
    fail("format 0", zero, PASS, "unsupported_version");
    let mut greedy = good.clone();
    greedy[8..12].copy_from_slice(&(512 * 1024u32).to_le_bytes());
    fail("asks for 512 MiB: refused before deriving any key", greedy, PASS, "damaged");
    let mut greedy_wrong = good.clone();
    greedy_wrong[8..12].copy_from_slice(&(512 * 1024u32).to_le_bytes());
    fail(
        "asks for 512 MiB, with a wrong passphrase: still damaged (no key derived)",
        greedy_wrong,
        "wrong horse battery staple",
        "damaged",
    );
    let mut tiny = good.clone();
    tiny[8..12].copy_from_slice(&7u32.to_le_bytes());
    fail("asks for 7 KiB, under Argon2's minimum", tiny, PASS, "damaged");
    let mut short_m = good.clone();
    short_m[8..12].copy_from_slice(&8u32.to_le_bytes());
    short_m[16..20].copy_from_slice(&2u32.to_le_bytes());
    fail("8 KiB with 2 lanes: under 8 x lanes", short_m, PASS, "damaged");
    let mut passes = good.clone();
    passes[12..16].copy_from_slice(&11u32.to_le_bytes());
    fail("asks for 11 passes", passes, PASS, "damaged");
    let mut lanes = good.clone();
    lanes[16..20].copy_from_slice(&5u32.to_le_bytes());
    fail("asks for 5 lanes", lanes, PASS, "damaged");
    let mut trailing = v3.clone();
    trailing.push(0);
    fail("opens, but a byte after the last account", seal_raw(trailing, 3, PASS, FAST), PASS, "damaged");
    let dup = {
        let mut c = contents_v(&list, 3);
        let one = contents_v(&accounts_from(&json!([accounts_json(&list)[0].clone()])), 3);
        c[..4].copy_from_slice(&4u32.to_le_bytes());
        c.extend_from_slice(&one[4..]);
        c
    };
    fail("opens, but the same account twice", seal_raw(dup, 3, PASS, FAST), PASS, "damaged");
    let bad_site = {
        let mut c = 1u32.to_le_bytes().to_vec();
        for f in [b"X".as_slice(), b"y", &[1u8; 10]] {
            c.extend_from_slice(&u16::try_from(f.len()).unwrap().to_le_bytes());
            c.extend_from_slice(f);
        }
        c.extend_from_slice(&[0, 6, 30]);
        c.extend_from_slice(&10u16.to_le_bytes());
        c.extend_from_slice(b"GitHub.com");
        c
    };
    fail("opens, but a website not in stored form", seal_raw(bad_site, 3, PASS, FAST), PASS, "damaged");
    let bad_digits = {
        let mut c = contents_v(&v1_list, 3);
        let n = c.len();
        c[n - 4] = 7;
        c
    };
    fail("opens, but 7-digit codes", seal_raw(bad_digits, 3, PASS, FAST), PASS, "damaged");

    let contents = vec![
        json!({ "name": "three accounts, format 3", "accounts": accounts_json(&list), "contentsHex": hex(&v3) }),
        json!({ "name": "no accounts", "accounts": [], "contentsHex": hex(&vault::serialise(&Accounts::default()).unwrap()) }),
    ];
    let passphrases: Vec<Value> = [
        ("eleven char", false),
        ("twelve chars", true),
        ("ünïcödé 12ch", true),
        ("🔑🔑🔑🔑🔑🔑🔑🔑🔑🔑🔑", false),
        ("🔑🔑🔑🔑🔑🔑🔑🔑🔑🔑🔑🔑", true),
    ]
    .iter()
    .map(|(p, ok)| json!({ "passphrase": p, "accepted": ok }))
    .collect();
    json!({
        "format": FORMAT,
        "about": "Opening .halb backups (spec §2), the contents serialisation (spec §3), and the passphrase minimum (spec §2.4). fileBase64 is the whole file; secretHex the decoded setup key.",
        "open": opens,
        "contents": contents,
        "passphrases": passphrases,
    })
}

fn check_backup(v: &Value) {
    for c in v["open"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let file = B64.decode(c["fileBase64"].as_str().unwrap()).unwrap();
        let got = backup::restore(&file, c["passphrase"].as_str().unwrap());
        match (&c["error"], got) {
            (Value::String(code), Err(e)) => assert_eq!(backup_error_code(&e), code, "{name}"),
            (Value::Null, Ok(list)) => assert_eq!(accounts_json(&list), c["accounts"], "{name}"),
            (want, got) => panic!("{name}: wanted {want}, got {got:?}"),
        }
    }
    for c in v["contents"].as_array().unwrap() {
        let list = accounts_from(&c["accounts"]);
        let want = c["contentsHex"].as_str().unwrap();
        assert_eq!(hex(&vault::serialise(&list).unwrap()), want, "{}", c["name"]);
        assert_eq!(accounts_json(&vault::deserialise(&unhex(want)).unwrap()), c["accounts"]);
    }
    for c in v["passphrases"].as_array().unwrap() {
        let p = c["passphrase"].as_str().unwrap();
        let made = backup::seal_for_vectors(Zeroizing::new(vec![0; 4]), 3, p, FAST.0, FAST.1, FAST.2);
        assert_eq!(made.is_ok(), c["accepted"].as_bool().unwrap(), "{p:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// otpauth.json: setup links

fn parse_error_code(e: &ParseError) -> &'static str {
    match e {
        ParseError::NotOtpAuth => "not_otpauth",
        ParseError::Hotp => "hotp",
        ParseError::Unsupported("Algorithm", _) => "unsupported_algorithm",
        ParseError::Unsupported("Digits", _) => "unsupported_digits",
        ParseError::Unsupported(_, _) => "unsupported_period",
        ParseError::BadSecret => "bad_secret",
        ParseError::Malformed => "malformed",
    }
}

const OTPAUTH_INPUTS: &[&str] = &[
    "otpauth://totp/ACME%20Co:jane%40example.net?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=ACME%20Co&algorithm=SHA1&digits=6&period=30",
    "OTPAUTH://TOTP/jane?secret=jbswy3dpehpk3pxpjbswy3dpehpk3pxp",
    "  otpauth://totp/Old:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=New  ",
    "otpauth://totp/Old:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=",
    "otpauth://totp/%20Spaced%20:%20name%20?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
    "otpauth://totp/a+b:c+d?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
    "otpauth://totp/x:y:z?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
    "otpauth://totp/Bank:me?SECRET=JBSWY3DP%20EHPK3PXP%3D%3D&Algorithm=sha256&DIGITS=8&Period=60",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&algorithm=SHA512&image=https%3A%2F%2Fexample.com%2Fa.png",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&secret=KRSXG5CTMVRXEZLUKRSXG5CTMVRXEZLU",
    "otpauth://totp/x?&&secret=JBSWY3DPEHPK3PXP&&",
    "otpauth://totp/Z%C3%BC%C3%9Fe:%E4%BE%8B?secret=JBSWY3DPEHPK3PXP",
    "otpauth://totp/x?secret=GEZDGNBV",
    "otpauth://totp/x?secret=GEZDGNBVGY",
    "https://example.net",
    "otpauth:/",
    "otpauth://",
    "otpauth://totp",
    "otpauth://steam/x?secret=JBSWY3DPEHPK3PXP",
    "otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP&counter=1",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&algorithm=MD5",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&algorithm=sha384",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=7",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=%3Cscript%3E",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=15",
    "otpauth://totp/x?secret=NOT*BASE32",
    "otpauth://totp/x?secret=JBSWY3DP",
    "otpauth://totp/x",
    "otpauth://totp/x?secret=",
    "otpauth://totp/%E2%28?secret=JBSWY3DPEHPK3PXP",
    "otpauth://totp/%4?secret=JBSWY3DPEHPK3PXP",
    "otpauth://totp/Issuer:?secret=JBSWY3DPEHPK3PXP",
    "otpauth://totp/?secret=JBSWY3DPEHPK3PXP",
    "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&issuer=%ZZ",
    "otpauth://totp/é?secret=ÿ",
];

/// The fixed inputs, plus whitespace and length-limit cases built in code.
fn otpauth_inputs() -> Vec<String> {
    const S: &str = "JBSWY3DPEHPK3PXP";
    let mut v: Vec<String> = OTPAUTH_INPUTS.iter().map(|s| (*s).to_owned()).collect();
    let base = format!("otpauth://totp/x?secret={S}");
    let name = |n: usize| "a".repeat(n);
    let secret = |bytes: usize| "A".repeat((bytes * 8).div_ceil(5));
    v.extend([
        // Trimming the whole link: Unicode White_Space (U+0085 and U+3000 yes, U+FEFF no).
        format!("\u{85}{base}\u{85}"),
        format!("\u{3000}{base}\u{3000}"),
        format!("\u{feff}{base}"),
        // Trimming the label's parts after decoding (U+3000, U+0085; U+FEFF is kept).
        format!("otpauth://totp/%E3%80%80Name%C2%85:%C2%85acct%E3%80%80?secret={S}"),
        format!("otpauth://totp/%EF%BB%BFName:acct?secret={S}"),
        // Inside a secret: ASCII whitespace is skipped (space, tab, LF, FF, CR), nothing else.
        "otpauth://totp/x?secret=JBSW%20Y3DP%09EHPK%0A3PXP%0C%0D".to_owned(),
        "otpauth://totp/x?secret=JBSWY3DP%0BEHPK3PXP".to_owned(),
        "otpauth://totp/x?secret=JBSWY3DP%E3%80%80EHPK3PXP".to_owned(),
        "otpauth://totp/x?secret=JBSWY3DP%C2%85EHPK3PXP".to_owned(),
        // Duplicate parameters: each is checked in order; among good ones, the last wins.
        format!("{base}&digits=7&digits=6"),
        format!("{base}&digits=6&digits=8"),
        format!("otpauth://totp/x?secret=%ZZ&secret={S}"),
        format!("otpauth://totp/x?secret=NOT*BASE32&secret={S}"),
        // Limits: names up to 1024 bytes, the decoded secret up to 256 bytes.
        format!("otpauth://totp/{}?secret={S}", name(1024)),
        format!("otpauth://totp/{}?secret={S}", name(1025)),
        format!("{base}&issuer={}", name(1024)),
        format!("{base}&issuer={}", name(1025)),
        format!("otpauth://totp/{}:x?secret={S}", name(1025)),
        format!("otpauth://totp/x?secret={}", secret(255)),
        format!("otpauth://totp/x?secret={}", secret(256)),
        format!("otpauth://totp/x?secret={}", secret(257)),
    ]);
    v
}

fn otpauth_case(uri: &str) -> Value {
    match otpauth::parse(uri) {
        Ok(a) => json!({ "uri": uri, "issuer": a.issuer, "account": a.account, "secretHex": hex(&a.secret),
                         "algorithm": algorithm_name(a.settings.algorithm), "digits": a.settings.digits, "period": a.settings.period }),
        Err(e) => json!({ "uri": uri, "error": parse_error_code(&e), "message": e.to_string() }),
    }
}

fn make_otpauth() -> Value {
    let list = sample();
    let mut adds = Accounts::default();
    let first = "otpauth://totp/GitHub:octo?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";
    adds.add_uri(first).unwrap();
    let add = |uri: &str, list: &mut Accounts| match list.add_uri(uri) {
        Ok(_) => json!({ "uri": uri, "added": true }),
        Err(AddError::Duplicate) => {
            json!({ "uri": uri, "added": false, "error": "duplicate", "message": AddError::Duplicate.to_string() })
        }
        Err(e) => json!({ "uri": uri, "added": false, "error": "parse", "message": e.to_string() }),
    };
    let duplicates = vec![
        add(first, &mut adds),
        add("otpauth://totp/GitHub:octo-work?secret=JBSWY3DPEHPK3PXP&issuer=GitHub", &mut adds),
        add("otpauth://totp/github:octo?secret=JBSWY3DPEHPK3PXP&issuer=github", &mut adds),
    ];
    drop(list);
    json!({
        "format": FORMAT,
        "about": "Reading otpauth:// setup links (spec §4). On success: issuer, account, the decoded secret, code settings. On refusal: a stable error code; message is the phone apps' sentence, for reference. duplicates: adding links one after another to one list, starting with the first (spec §4.5).",
        "parse": otpauth_inputs().iter().map(|u| otpauth_case(u)).collect::<Vec<_>>(),
        "duplicates": { "start": [first], "then": duplicates },
    })
}

fn check_otpauth(v: &Value) {
    for c in v["parse"].as_array().unwrap() {
        let uri = c["uri"].as_str().unwrap();
        let mut got = otpauth_case(uri);
        if c.get("message").is_none() {
            got.as_object_mut().unwrap().remove("message");
        }
        assert_eq!(&got, c, "{uri}");
    }
    let mut list = Accounts::default();
    for u in v["duplicates"]["start"].as_array().unwrap() {
        list.add_uri(u.as_str().unwrap()).unwrap();
    }
    for c in v["duplicates"]["then"].as_array().unwrap() {
        let got = list.add_uri(c["uri"].as_str().unwrap());
        assert_eq!(got.is_ok(), c["added"].as_bool().unwrap(), "{}", c["uri"]);
    }
}

// ---------------------------------------------------------------------------------------------
// totp.json: codes at fixed times

fn code_case(secret: &[u8], algorithm: Algorithm, digits: u8, period: u8, time: u64) -> Value {
    let mut list = Accounts::default();
    list.insert(
        OtpAuth {
            issuer: String::new(),
            account: "x".into(),
            secret: Zeroizing::new(secret.to_vec()),
            settings: CodeSettings { algorithm, digits, period },
        },
        String::new(),
    )
    .unwrap();
    let c = list.items()[0].code_at(time);
    json!({ "secretHex": hex(secret), "algorithm": algorithm_name(algorithm), "digits": digits, "period": period,
            "unixTime": time, "code": c.digits, "display": c.display, "secondsLeft": c.seconds_left })
}

fn make_totp() -> Value {
    // RFC 6238 appendix B's keys: the ASCII digits, repeated to each hash's length.
    let k20 = b"12345678901234567890".to_vec();
    let k32 = b"12345678901234567890123456789012".to_vec();
    let k64 = b"1234567890123456789012345678901234567890123456789012345678901234".to_vec();
    let mut cases = Vec::new();
    for t in [59u64, 1_111_111_109, 1_111_111_111, 1_234_567_890, 2_000_000_000, 20_000_000_000] {
        cases.push(code_case(&k20, Algorithm::Sha1, 8, 30, t));
        cases.push(code_case(&k32, Algorithm::Sha256, 8, 30, t));
        cases.push(code_case(&k64, Algorithm::Sha512, 8, 30, t));
    }
    for t in [0u64, 29, 30, 59, 60, 1_700_000_000, 1_700_000_029] {
        cases.push(code_case(&k20, Algorithm::Sha1, 6, 30, t));
        cases.push(code_case(&k20, Algorithm::Sha1, 6, 60, t));
    }
    let short = otpauth::parse("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP").unwrap();
    cases.push(code_case(&short.secret, Algorithm::Sha1, 6, 30, 1_700_000_000));
    json!({
        "format": FORMAT,
        "about": "Codes (spec §5): RFC 6238 with the account's hash, digits and period. code is zero-padded; display splits it in two halves with one space; secondsLeft = period - unixTime mod period. The 8-digit SHA cases are RFC 6238 appendix B.",
        "codes": cases,
    })
}

fn check_totp(v: &Value) {
    for c in v["codes"].as_array().unwrap() {
        let n = |k: &str| c[k].as_u64().unwrap();
        let got = code_case(
            &unhex(c["secretHex"].as_str().unwrap()),
            algorithm_from(c["algorithm"].as_str().unwrap()),
            u8::try_from(n("digits")).unwrap(),
            u8::try_from(n("period")).unwrap(),
            n("unixTime"),
        );
        assert_eq!(&got, c);
    }
}

// ---------------------------------------------------------------------------------------------
// website.json

const WEBSITE_INPUTS: &[&str] = &[
    "github.com",
    "  GitHub.com ",
    "https://www.github.com/login?return=/x#top",
    "http://user:pw@accounts.example.co.uk:8443/path",
    "example.com.",
    "www.example.org",
    "www.www.example.org",
    "xn--bcher-kva.example",
    "bücher.example",
    "https://BÜCHER.example/shop",
    "例え.テスト",
    "ｇｉｔｈｕｂ．ｃｏｍ",
    "github.com/path",
    "github.com?x=1",
    "github.com#frag",
    "a.b.c.d.example",
    "1password.com",
    "example.123",
    "",
    "   ",
    "localhost",
    "github",
    "192.168.1.1",
    "git hub.com",
    "-github.com",
    "github-.com",
    "github..com",
    "[::1]",
    "http://",
    "www.",
    "a_b.example",
    "Straße.de",
    "xn--zca.example",
    "GITHUB.COM",
    "HTTPS://WWW.GITHUB.COM/",
    "\u{5d0}a.example",
    "a\u{5d0}.example",
    "\u{5d0}\u{5d1}.example",
    "\u{3000}github.com\u{3000}",
    "\u{85}github.com",
    "\u{feff}github.com",
    "git\u{200d}hub.com",
    "xn--a.example",
];

fn make_website() -> Value {
    let normalise: Vec<Value> = WEBSITE_INPUTS
        .iter()
        .map(|i| match website::normalise(i) {
            Ok(d) => json!({ "input": i, "stored": d, "display": website::display(&d) }),
            Err(_) => json!({ "input": i, "error": "invalid_website" }),
        })
        .collect();
    let matches: Vec<Value> = [
        ("github.com", "github.com"),
        ("github.com", "gist.github.com"),
        ("github.com", "GIST.GitHub.com."),
        ("github.com", "github.com.evil.example"),
        ("github.com", "notgithub.com"),
        ("github.com", "com"),
        ("", "github.com"),
        ("xn--bcher-kva.example", "shop.xn--bcher-kva.example"),
        ("xn--bcher-kva.example", "bücher.example"),
        ("xn--bcher-kva.example", "shop.bücher.example"),
    ]
    .iter()
    .map(|(w, h)| json!({ "website": w, "host": h, "matches": website::matches(w, h) }))
    .collect();
    json!({
        "format": FORMAT,
        "about": "Websites (spec §6, DM26): what to store for typed or pasted input, how it displays, and which page hosts it matches.",
        "normalise": normalise,
        "matches": matches,
    })
}

fn check_website(v: &Value) {
    for c in v["normalise"].as_array().unwrap() {
        let i = c["input"].as_str().unwrap();
        match website::normalise(i) {
            Ok(d) => {
                assert_eq!(c["stored"], d, "{i:?}");
                assert_eq!(c["display"], website::display(&d), "{i:?}");
            }
            Err(_) => assert_eq!(c["error"], "invalid_website", "{i:?}"),
        }
    }
    for c in v["matches"].as_array().unwrap() {
        let got = website::matches(c["website"].as_str().unwrap(), c["host"].as_str().unwrap());
        assert_eq!(c["matches"], got, "{c}");
    }
}

// ---------------------------------------------------------------------------------------------
// merge.json: restoring a backup into a vault that has accounts (DM13), and checking one (§7a)

fn make_merge() -> Value {
    let here = sample();
    let mut renamed = here.clone();
    let id = renamed.items()[0].id;
    renamed.edit(id, "GitHub (work)", "octo").unwrap();
    let backup = accounts_from(&json!([
        { "issuer": "GitHub (work)", "account": "octo", "secretHex": "48656c6c6f21deadbeef48656c6c6f21deadbeef",
          "algorithm": "SHA1", "digits": 6, "period": 30, "website": "" },
        { "issuer": "Bank", "account": "me", "secretHex": "a1a2a3a4a5a6a7a8a9aa",
          "algorithm": "SHA1", "digits": 6, "period": 30, "website": "bank.example" },
    ]));
    let mut merged = here.clone();
    let m = merged.merge(&backup);
    let missing: Vec<usize> = here
        .missing_from(&backup)
        .iter()
        .map(|id| here.items().iter().position(|a| a.id == *id).unwrap())
        .collect();
    let _ = renamed;
    json!({
        "format": FORMAT,
        "about": "Merging (spec §7, DM13): a backup's account is the same account as one here when the decoded setup keys are equal, whatever the names; those are skipped and the rest are appended in the backup's order. missingIndexes: positions (0-based) of the accounts here that the backup lacks, the Check backup file answer.",
        "cases": [{
            "here": accounts_json(&here),
            "backup": accounts_json(&backup),
            "result": accounts_json(&merged),
            "added": m.added,
            "skipped": m.skipped,
            "missingIndexes": missing,
        }],
    })
}

fn check_merge(v: &Value) {
    for c in v["cases"].as_array().unwrap() {
        let here = accounts_from(&c["here"]);
        let backup = accounts_from(&c["backup"]);
        let mut merged = here.clone();
        let m = merged.merge(&backup);
        assert_eq!(accounts_json(&merged), c["result"]);
        assert_eq!((json!(m.added), json!(m.skipped)), (c["added"].clone(), c["skipped"].clone()));
        let missing: Vec<usize> = here
            .missing_from(&backup)
            .iter()
            .map(|id| here.items().iter().position(|a| a.id == *id).unwrap())
            .collect();
        assert_eq!(json!(missing), c["missingIndexes"]);
    }
}

#[test]
fn vectors_backup() {
    run("backup.json", make_backup, check_backup);
}

#[test]
fn vectors_otpauth() {
    run("otpauth.json", make_otpauth, check_otpauth);
}

#[test]
fn vectors_totp() {
    run("totp.json", make_totp, check_totp);
}

#[test]
fn vectors_website() {
    run("website.json", make_website, check_website);
}

#[test]
fn vectors_merge() {
    run("merge.json", make_merge, check_merge);
}
