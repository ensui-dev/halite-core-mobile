# Halite Vault: compatibility spec (version 1)

What every Halite Vault implementation must do the same way, so that a backup made by one opens
in another and they all show the same codes. It covers the backup file, the accounts inside it,
setup links, codes, websites and merging. It doesn't cover screens, storage on a device or
sync; the sync protocol has its own design.

The vectors in `vectors/` are part of this spec. An implementation conforms when it passes every
case in them. Where this text and the vectors disagree, the vectors are what the existing apps do;
report the difference.

Byte order is little-endian unless a section says otherwise. "Bytes" are octets; text is UTF-8.

**Whitespace** has two meanings here, and neither is JavaScript's `\s` or `trim()`:
- **Unicode whitespace**: the Unicode `White_Space` property (U+0009–U+000D, U+0020, U+0085,
  U+00A0, U+1680, U+2000–U+200A, U+2028, U+2029, U+202F, U+205F, U+3000). It includes U+0085 and
  excludes U+FEFF (JavaScript's `trim()` does the opposite). Rust's `str::trim` uses it.
- **ASCII whitespace**: U+0020 space, U+0009 tab, U+000A line feed, U+000C form feed, U+000D
  carriage return. Not U+000B.

"Trim" means removing Unicode whitespace from both ends.

## 1. Error codes

Each refusal has a stable code. Apps map codes to their own copy; the vectors also carry the phone
apps' sentence as `message`, for reference only.

| Code | Meaning |
| --- | --- |
| `weak_passphrase` | A new backup's passphrase is shorter than 12 characters (§2.4). |
| `not_a_backup` | The file doesn't start with `HALB` and a format byte. |
| `unsupported_version` | A backup format this reader doesn't know (0, or newer than 3). |
| `wrong_passphrase` | Decryption failed: a wrong passphrase, or a changed or truncated file. The two can't be told apart. |
| `damaged` | Unreasonable key-derivation costs, or contents that decrypt but don't parse (§3). |
| `not_otpauth`, `hotp`, `unsupported_algorithm`, `unsupported_digits`, `unsupported_period`, `bad_secret`, `malformed` | Setup links (§4). |
| `duplicate` | The account is already in the vault (§4.5). |
| `invalid_website` | Input that isn't a website (§6). |

## 2. Backup files (`.halb`)

### 2.1 Layout

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 4 | Magic `HALB` (ASCII). |
| 4 | 1 | Format: 3 is written; 1, 2 and 3 are read (§3). |
| 5 | 3 | Reserved, all zero. |
| 8 | 4 | Argon2id memory cost `m`, in KiB (u32). |
| 12 | 4 | Argon2id passes `t` (u32). |
| 16 | 4 | Argon2id lanes `p` (u32). |
| 20 | 16 | Salt, random. |
| 36 | 12 | Nonce, random. |
| 48 | n + 16 | ChaCha20-Poly1305 ciphertext of the contents (§3), with its 16-byte tag. |

The **associated data** is bytes 0 to 35 (magic through salt), so no header field can be changed
without failing decryption.

This layout and associated data are the same in formats 1, 2 and 3; only the contents inside the
ciphertext differ (§3).

### 2.2 Writing

- Format 3, reserved bytes zero.
- `m = 65536` (64 MiB), `t = 3`, `p = 1`.
- A fresh random salt and nonce from a cryptographic source for every file.
- Key: Argon2id (version 0x13), output 32 bytes, password = the passphrase's UTF-8 bytes exactly
  as typed (§2.4), salt as above.
- Encrypt the contents with ChaCha20-Poly1305 (RFC 8439) under that key and nonce, with the
  associated data above.

### 2.3 Reading

In this order, so a crafted file costs nothing before the checks:
1. Fewer than 5 bytes, or the first 4 aren't `HALB`: `not_a_backup`.
2. Format byte not 1, 2 or 3: `unsupported_version`.
3. Shorter than 64 bytes (header, nonce and tag), or reserved bytes not zero: `wrong_passphrase`.
4. `m` outside 8 to 262144 (256 MiB), `t` outside 1 to 10, or `p` outside 1 to 4: `damaged`.
   Never derive a key for those. (`m` below 8 × `p`, which Argon2 refuses, is also `damaged`.)
5. Derive the key with the file's own `m`, `t`, `p` and salt, then decrypt. A failed tag:
   `wrong_passphrase`.
6. Parse the contents in the file's format (§3). Any failure: `damaged`.

A reader must honour the file's parameters, not assume the defaults; most vectors use fast ones
(`m = 256`, `t = 1`) so tests run quickly. Argon2id at 64 MiB takes about a second on a phone;
browsers need a WebAssembly Argon2 in a Worker.

### 2.4 Passphrases

- At least **12 characters**, counted as Unicode scalar values (code points), not bytes or UTF-16
  units: 11 emoji are refused, 12 are accepted.
- Used as UTF-8 bytes **without Unicode normalisation**. "ä" typed as one code point (NFC) and as
  "a" plus a combining mark (NFD) are different passphrases; the vectors include that case.
  Implementations must not normalise, or they won't open existing backups.

## 3. Contents

The plaintext inside a backup (and inside the phone apps' own vault file). Formats differ only in
the per-account fields.

```
count: u32
then, count times:
  issuer:  u16 length, UTF-8 bytes (may be empty; at most 1024 bytes)
  account: u16 length, UTF-8 bytes (1 to 1024 bytes)
  secret:  u16 length, bytes      (1 to 256 bytes: the decoded setup key)
  format ≥ 2:  algorithm: u8 (0 SHA1, 1 SHA256, 2 SHA512), digits: u8, period: u8
  format 3:    website: u16 length, ASCII bytes (empty, or a stored-form domain, §6; at most 253)
```

Reading refuses (`damaged`):
- more than 10,000 accounts, or a length over its limit;
- text that isn't valid UTF-8; an empty account or secret;
- an algorithm byte above 2; digits other than 6 or 8; a period other than 30 or 60;
- a website that isn't already in stored form (normalising it would give something else);
- the same account twice (same issuer, account and secret: §4.5);
- any bytes left after the last account.

Format 1 accounts get SHA1, 6 digits, 30 seconds. Formats 1 and 2 have no websites (empty).
Writing always uses format 3. Accounts keep their order.

## 4. Setup links (`otpauth://`)

Google's Key URI Format, read leniently where real services differ, strictly where a mistake
would give wrong codes.

### 4.1 Shape

1. Trim the link (Unicode whitespace; a leading U+FEFF stays, so the link is `not_otpauth`).
2. The first 10 characters must be `otpauth://`, in any case; otherwise `not_otpauth`.
3. Then `<type>/<label>[?<query>]`. No `/` after the type: `malformed`.
4. Type `hotp` (ASCII case-insensitive): `hotp`. Type other than `totp` (ASCII
   case-insensitive): `not_otpauth`.

### 4.2 Percent-decoding

Applies to the label and to every query value (including parameters that are then ignored):
- `%XX` with two hex digits is that byte; `%` followed by anything else, or too few characters:
  `malformed`;
- `+` is a space (form encoding, as many services write it);
- the decoded bytes must be valid UTF-8: otherwise `malformed`.

Parameter names aren't decoded and are matched case-insensitively.

### 4.3 Label

Split the decoded label at its **first** `:`. Before it is the label's issuer, after it the
account; with no `:`, the whole label is the account and there is no label issuer. Trim both
(Unicode whitespace, so U+3000 and U+0085 go, U+FEFF stays). `x:y:z` is issuer `x`, account
`y:z`.

### 4.4 Parameters

Split the query at `&`, skip empty pieces, split each at its first `=` (a piece without `=` has
an empty value). Take the pieces **in query order**, each one fully: percent-decode its value,
then check it. The first piece that fails ends parsing with its error, even if a later piece of
the same name would be fine (`digits=7&digits=6` is `unsupported_digits`; `secret=%ZZ&secret=…`
is `malformed`). Among pieces that pass, a later one replaces an earlier one (`digits=6&digits=8`
gives 8). The secret is decoded only at the end, so `secret=NOT*BASE32&secret=<good>` is accepted
with the good one.

| Name | Accepted values | Otherwise |
| --- | --- | --- |
| `secret` | Base32 (below), decoding to 10 to 256 bytes | `bad_secret` |
| `issuer` | Any text, trimmed | `malformed` if the chosen issuer is over 1024 bytes (below) |
| `algorithm` | `SHA1`, `SHA256`, `SHA512`, any case. Default SHA1. | `unsupported_algorithm` |
| `digits` | `6` or `8`, exactly. Default 6. | `unsupported_digits` |
| `period` | `30` or `60`, exactly. Default 30. | `unsupported_period` |

Other parameters (`image`, `counter`…) are ignored, but their values must still percent-decode.

**Which error is reported**, in this order:
1. §4.1: `not_otpauth`, a missing `/` after the type (`malformed`), `hotp`, a type that isn't
   `totp` (`not_otpauth`);
2. the label's percent-decoding (`malformed`);
3. the query pieces in order, as above;
4. a missing, undecodable, too short or too long secret (`bad_secret`);
5. an empty account (`malformed`);
6. the chosen issuer or the account over 1024 bytes (`malformed`). These are the contents' limits
   (§3), refused here so a link never makes a vault that can't be saved.

**Base32** (RFC 4648 alphabet `A–Z2–7`): ignore ASCII whitespace (see the top: not U+000B, U+0085
or U+3000) and `=` anywhere, accept lower case, refuse any other character. Decode 5 bits per character; leftover bits at the end are
dropped. A missing secret is `bad_secret`.

**Issuer:** a non-empty `issuer` parameter wins over the label's issuer; an empty one is ignored.

### 4.5 Adding to a vault

An account is a **duplicate** when another has the same issuer, the same account and the same
secret (exact, case-sensitive comparison). The same secret under other names is a new account
when added from a link, but counts as the same account when merging (§7).

## 5. Codes

RFC 6238 TOTP with the account's settings:
- counter = floor(unixTime / period), as 8 bytes big-endian;
- HMAC with SHA1, SHA256 or SHA512 over the counter, keyed with the secret;
- RFC 4226 dynamic truncation, then modulo 10^digits;
- `code`: zero-padded to `digits`;
- `display`: the code split into two equal halves with one space (`123 456`, `1234 5678`);
- `secondsLeft` = period − (unixTime mod period), from 1 to period.

Times are whole seconds; implementations take the time as an input (the vectors use fixed ones,
up to the year 2603).

## 6. Websites (DM26)

An account's optional website, stored as a bare ASCII domain so AutoFill can match it.

### 6.1 Normalising input

1. Trim (Unicode whitespace). Empty input means no website (stored as empty).
2. Drop everything up to and including `://`, if present.
3. Cut at the first `/`, `?` or `#`.
4. Keep what follows the last `@`.
5. Cut at the first `:`.
6. Remove trailing dots, then apply UTS 46 ToASCII as WHATWG URL's "domain to ASCII" does with
   beStrict false: CheckHyphens false, CheckBidi true, CheckJoiners true, UseSTD3ASCIIRules
   false, Transitional_Processing false, VerifyDnsLength false (step 8 checks lengths). The
   UTS 46 mapping does the lower-casing (`GITHUB.COM` is `github.com`), maps full-width
   characters (`ｇｉｔｈｕｂ．ｃｏｍ`), drops ignored code points such as U+FEFF, and keeps `ß`
   (`Straße.de` is `xn--strae-oqa.de`). Any UTS 46 error (a bidi or joiner failure, an invalid
   Punycode label): `invalid_website`.
7. Remove one leading `www.`.
8. The result must be a domain: at most 253 bytes, at least two labels, each 1 to 63 of `a–z`,
   `0–9`, `-`, not starting or ending with `-`, and the last label not all digits (so no IP
   addresses). Otherwise `invalid_website`.

`display` is the stored domain converted back to Unicode (`xn--bcher-kva.example` shows as
`bücher.example`).

### 6.2 Matching a page

A stored website matches a page host when the host, trimmed, without trailing dots and with ASCII
letters lower-cased, equals it or ends with `.` followed by it. The host must already be in ASCII
(Punycode) form, as browsers and AutoFill give it; a Unicode host isn't converted and doesn't
match (`bücher.example` doesn't match `xn--bcher-kva.example`). An empty website matches nothing. `github.com` matches
`gist.github.com`, not `github.com.evil.example` or `notgithub.com`.

## 7. Merging a backup into a vault (DM13)

Restoring into a vault that already has accounts:
- a backup account is **the same account** as one here when their decoded secrets are equal,
  whatever the names, settings or website; it's skipped (and counted as skipped);
- every other backup account is appended, in the backup's order, with its names, settings and
  website (counted as added);
- accounts here are never changed or removed.

**Checking a backup** (vault.md §7a) uses the same comparison: the accounts here whose secret no
backup account has are the ones missing from it, in the vault's order.

## 8. Versioning

This is spec version 1, and the vectors are `"format": 1`. A change to anything above that could
make two implementations disagree is a new spec version, with new vectors; a new backup or
contents format is also a new format byte (§2.1), and readers keep reading the old ones.

Open question for a future version: normalising passphrases to NFC (§2.4) would avoid the NFD trap
but needs a new backup format, since existing files were made without it.
