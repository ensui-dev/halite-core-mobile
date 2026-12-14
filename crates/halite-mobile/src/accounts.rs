//! The authenticator's accounts and their current codes. In the prototypes the list
//! lives in memory; M1 replaces that with the encrypted vault.

use std::fmt;

use ring::hmac;
use zeroize::Zeroizing;

use crate::otpauth::{self, Algorithm, CodeSettings, OtpAuth, ParseError};
use crate::website::{self, InvalidWebsite};

/// One account in the authenticator.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// Stable ID within the list.
    pub id: u64,
    /// The service, possibly empty.
    pub issuer: String,
    /// The account name at that service.
    pub account: String,
    /// Wiped from memory when the account is dropped.
    secret: Zeroizing<Vec<u8>>,
    /// How its codes are made.
    pub settings: CodeSettings,
    /// Where its codes are used, as a bare domain (`github.com`), so AutoFill can suggest
    /// them there (DM26); empty when not set. Always in [`website::normalise`]'s form.
    pub website: String,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("id", &self.id)
            .field("issuer", &self.issuer)
            .field("account", &self.account)
            .field("settings", &self.settings)
            .field("website", &self.website)
            .finish_non_exhaustive()
    }
}

/// A code as a screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// The digits in two groups (`123 456`, `1234 5678`), easier to read and type.
    pub display: String,
    /// The digits alone (what gets copied).
    pub digits: String,
    /// Seconds until the next code (1 to the period).
    pub seconds_left: u64,
    /// Seconds each code lasts (30 or 60).
    pub period: u64,
}

impl Account {
    /// What to show as the title: the issuer, or the account when there's none.
    #[must_use]
    pub fn title(&self) -> &str {
        if self.issuer.is_empty() { &self.account } else { &self.issuer }
    }

    /// The shared secret, for the vault's serialisation only.
    pub(crate) fn secret(&self) -> &[u8] {
        &self.secret
    }

    /// The code at `unix_time`.
    #[must_use]
    pub fn code_at(&self, unix_time: u64) -> Code {
        let CodeSettings { algorithm, digits, period } = self.settings;
        let period = u64::from(period);
        let code = totp(&self.secret, algorithm, unix_time / period, u32::from(digits));
        let digits = format!("{code:0width$}", width = usize::from(digits));
        let half = digits.len() / 2;
        Code {
            display: format!("{} {}", &digits[..half], &digits[half..]),
            digits,
            seconds_left: period - unix_time % period,
            period,
        }
    }
}

/// RFC 6238: the code for time step `step` (RFC 4226's dynamic truncation of the HMAC).
fn totp(secret: &[u8], algorithm: Algorithm, step: u64, digits: u32) -> u32 {
    let hash = match algorithm {
        Algorithm::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        Algorithm::Sha256 => hmac::HMAC_SHA256,
        Algorithm::Sha512 => hmac::HMAC_SHA512,
    };
    let tag = hmac::sign(&hmac::Key::new(hash, secret), &step.to_be_bytes());
    let mac = tag.as_ref();
    let offset = usize::from(mac[mac.len() - 1] & 0x0f);
    let binary = u32::from_be_bytes([mac[offset] & 0x7f, mac[offset + 1], mac[offset + 2], mac[offset + 3]]);
    binary % 10u32.pow(digits)
}

/// The accounts, in the order they were added.
#[derive(Debug, Clone, Default)]
pub struct Accounts {
    items: Vec<Account>,
    next_id: u64,
}

/// What merging a backup did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Merged {
    /// Accounts added.
    pub added: usize,
    /// Accounts already here (the same setup key), so not added.
    pub skipped: usize,
}

/// Why an account couldn't be added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    /// The URI was refused.
    Parse(ParseError),
    /// The same issuer, account and secret are already in the list.
    Duplicate,
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => e.fmt(f),
            Self::Duplicate => f.write_str("This account is already in Halite Vault."),
        }
    }
}

impl std::error::Error for AddError {}

/// Why an account couldn't be renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// The account no longer exists.
    Gone,
    /// The account name is empty.
    EmptyName,
    /// A name is longer than the vault allows.
    TooLong,
    /// Another account already has these names and secret.
    Duplicate,
    /// The website isn't one.
    Website(InvalidWebsite),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => f.write_str("This account no longer exists."),
            Self::EmptyName => f.write_str("The account name can't be empty."),
            Self::TooLong => f.write_str("That name is too long."),
            Self::Duplicate => f.write_str("Another account already has these names."),
            Self::Website(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for EditError {}

impl Accounts {
    /// Gives these accounts (just read from the file) the ids `old` (this process's previous
    /// copy) had for the same accounts, so ids the screens hold stay valid after another
    /// process changed the file (the AutoFill extension and the app). An account is the same
    /// when issuer, account and setup key are equal, or else when its setup key is unique on
    /// both sides (it was renamed). New accounts get new ids, never an old one.
    pub(crate) fn adopt_ids(&mut self, old: &Accounts) {
        let unique =
            |list: &Accounts, a: &Account| list.items.iter().filter(|x| *x.secret == *a.secret).count() == 1;
        let mut taken = Vec::new();
        let mut ids = Vec::with_capacity(self.items.len());
        for a in &self.items {
            let exact = old.items.iter().find(|o| {
                o.issuer == a.issuer
                    && o.account == a.account
                    && *o.secret == *a.secret
                    && !taken.contains(&o.id)
            });
            let renamed = || {
                old.items.iter().find(|o| {
                    *o.secret == *a.secret && unique(old, o) && unique(self, a) && !taken.contains(&o.id)
                })
            };
            let id = exact.or_else(renamed).map(|o| o.id);
            if let Some(id) = id {
                taken.push(id);
            }
            ids.push(id);
        }
        let mut next = old.next_id.max(self.next_id);
        for (a, id) in self.items.iter_mut().zip(ids) {
            a.id = id.unwrap_or_else(|| {
                next += 1;
                next
            });
        }
        self.next_id = next;
    }

    /// The accounts.
    #[must_use]
    pub fn items(&self) -> &[Account] {
        &self.items
    }

    /// Adds an account from an `otpauth://` URI; returns its ID.
    ///
    /// # Errors
    /// [`AddError`] when the URI is refused or the account is already there.
    pub fn add_uri(&mut self, uri: &str) -> Result<u64, AddError> {
        self.add(otpauth::parse(uri).map_err(AddError::Parse)?)
    }

    /// Adds a parsed account; returns its ID.
    ///
    /// # Errors
    /// [`AddError::Duplicate`] when it's already there.
    pub fn add(&mut self, a: OtpAuth) -> Result<u64, AddError> {
        self.insert(a, String::new())
    }

    /// Adds a parsed account with its website (already in stored form).
    pub(crate) fn insert(&mut self, a: OtpAuth, website: String) -> Result<u64, AddError> {
        if self.items.iter().any(|x| x.issuer == a.issuer && x.account == a.account && *x.secret == *a.secret)
        {
            return Err(AddError::Duplicate);
        }
        self.next_id += 1;
        self.items.push(Account {
            id: self.next_id,
            issuer: a.issuer,
            account: a.account,
            secret: a.secret,
            settings: a.settings,
            website,
        });
        Ok(self.next_id)
    }

    /// Sets an account's website from what the person typed or pasted (a URL keeps only its
    /// domain); empty clears it.
    ///
    /// # Errors
    /// [`EditError::Gone`], or [`EditError::Website`] when it isn't a website.
    pub fn set_website(&mut self, id: u64, input: &str) -> Result<(), EditError> {
        let domain = website::normalise(input).map_err(EditError::Website)?;
        let item = self.items.iter_mut().find(|a| a.id == id).ok_or(EditError::Gone)?;
        item.website = domain;
        Ok(())
    }

    /// The accounts to suggest on a page at `host` (AutoFill, DM26): those whose website is
    /// that domain or a parent of it. None for accounts without a website.
    #[must_use]
    pub fn for_host(&self, host: &str) -> Vec<&Account> {
        self.items.iter().filter(|a| website::matches(&a.website, host)).collect()
    }

    /// Renames an account (issuer and account name; the secret stays). Names are trimmed;
    /// the account name can't be empty.
    ///
    /// # Errors
    /// [`EditError`] when the account is gone, the name is empty or too long, or another
    /// account would become identical.
    pub fn edit(&mut self, id: u64, issuer: &str, account: &str) -> Result<(), EditError> {
        let (issuer, account) = (issuer.trim(), account.trim());
        if account.is_empty() {
            return Err(EditError::EmptyName);
        }
        if issuer.len() > crate::vault::MAX_TEXT || account.len() > crate::vault::MAX_TEXT {
            return Err(EditError::TooLong);
        }
        let pos = self.items.iter().position(|a| a.id == id).ok_or(EditError::Gone)?;
        let secret = &self.items[pos].secret;
        if self
            .items
            .iter()
            .any(|x| x.id != id && x.issuer == issuer && x.account == account && *x.secret == **secret)
        {
            return Err(EditError::Duplicate);
        }
        let item = &mut self.items[pos];
        issuer.clone_into(&mut item.issuer);
        account.clone_into(&mut item.account);
        Ok(())
    }

    /// The accounts whose issuer or name contains `query` (case-insensitive); all of them
    /// for an empty query.
    #[must_use]
    pub fn matching(&self, query: &str) -> Vec<&Account> {
        let q = query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|a| {
                q.is_empty() || a.issuer.to_lowercase().contains(&q) || a.account.to_lowercase().contains(&q)
            })
            .collect()
    }

    /// Adds the accounts of `other` (a backup) that aren't here yet (DM13). A duplicate is an
    /// account with the same secret (setup key), whatever its names, so a renamed account
    /// isn't added twice: it's skipped whole, keeping this phone's names and website. Added
    /// accounts get new ids, and bring their website. Returns how many were added and how
    /// many were already here.
    pub fn merge(&mut self, other: &Accounts) -> Merged {
        let mut merged = Merged::default();
        for a in &other.items {
            if self.items.iter().any(|x| *x.secret == *a.secret) {
                merged.skipped += 1;
                continue;
            }
            self.next_id += 1;
            self.items.push(Account { id: self.next_id, ..a.clone() });
            merged.added += 1;
        }
        merged
    }

    /// The ids of the accounts here that `other` (a backup) doesn't have, in list order: the
    /// "Check backup file" answer (DM29, vault.md §7a). Compared by setup key, as when merging
    /// (DM13): a renamed account still counts as in the backup.
    #[must_use]
    pub fn missing_from(&self, other: &Accounts) -> Vec<u64> {
        self.items
            .iter()
            .filter(|a| !other.items.iter().any(|b| *b.secret == *a.secret))
            .map(|a| a.id)
            .collect()
    }

    /// Removes an account; whether it was there.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|a| a.id != id);
        self.items.len() != before
    }

    /// `count` made-up accounts with throwaway secrets, for screenshots and for measuring
    /// how smoothly a long list scrolls. Never real secrets.
    #[must_use]
    pub fn demo(count: usize) -> Self {
        const SERVICES: [&str; 8] =
            ["Halite ID", "Forgejo", "GitHub", "Cloudflare", "OVH", "Hetzner", "Proton", "Bank"];
        let mut list = Self::default();
        for i in 0..count {
            let mut secret = [0u8; 20];
            for (j, b) in secret.iter_mut().enumerate() {
                *b = u8::try_from((i * 31 + j * 7) % 251).unwrap_or(0);
            }
            let issuer = SERVICES[i % SERVICES.len()].to_owned();
            let _ = list.add(OtpAuth {
                issuer,
                account: format!("user{i}@example.net"),
                secret: secret.to_vec().into(),
                settings: CodeSettings::default(),
            });
        }
        list
    }
}

/// Seconds since the Unix epoch, now.
#[must_use]
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_match_rfc_6238_and_count_down() {
        // RFC 6238 appendix B, SHA-1 secret "12345678901234567890", T = 59 → 94287082 (8 digits).
        let mut list = Accounts::default();
        let id = list
            .add(OtpAuth {
                issuer: "RFC".into(),
                account: "test".into(),
                secret: b"12345678901234567890".to_vec().into(),
                settings: CodeSettings::default(),
            })
            .unwrap();
        let a = &list.items()[0];
        assert_eq!(a.id, id);
        let c = a.code_at(59);
        assert_eq!((c.digits.as_str(), c.display.as_str(), c.seconds_left), ("287082", "287 082", 1));
        assert_eq!(a.code_at(60).seconds_left, 30);
        assert_eq!(a.code_at(1_111_111_109).digits, "081804");
    }

    #[test]
    fn every_supported_setting_matches_rfc_6238() {
        // RFC 6238 appendix B: the seed per hash, 8 digits, 30 s steps.
        let seed = |n: usize| b"1234567890".iter().copied().cycle().take(n).collect::<Vec<u8>>();
        let cases = [
            (
                Algorithm::Sha1,
                seed(20),
                [(59, "94287082"), (1_111_111_109, "07081804"), (20_000_000_000, "65353130")],
            ),
            (
                Algorithm::Sha256,
                seed(32),
                [(59, "46119246"), (1_111_111_109, "68084774"), (20_000_000_000, "77737706")],
            ),
            (
                Algorithm::Sha512,
                seed(64),
                [(59, "90693936"), (1_111_111_109, "25091201"), (20_000_000_000, "47863826")],
            ),
        ];
        for (algorithm, secret, vectors) in cases {
            let mut list = Accounts::default();
            let settings = CodeSettings { algorithm, digits: 8, period: 30 };
            list.add(OtpAuth {
                issuer: String::new(),
                account: "rfc".into(),
                secret: secret.into(),
                settings,
            })
            .unwrap();
            for (t, want) in vectors {
                let c = list.items()[0].code_at(t);
                assert_eq!(c.digits, want, "{algorithm:?} at {t}");
                assert_eq!(c.display, format!("{} {}", &want[..4], &want[4..]));
            }
        }
    }

    #[test]
    fn a_60_second_code_lasts_60_seconds() {
        let mut list = Accounts::default();
        list.add_uri("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=60").unwrap();
        let a = &list.items()[0];
        assert_eq!((a.code_at(60).seconds_left, a.code_at(60).period), (60, 60));
        assert_eq!(a.code_at(119).seconds_left, 1);
        assert_eq!(a.code_at(60).digits, a.code_at(119).digits, "one code for the whole minute");
        assert_ne!(a.code_at(119).digits, a.code_at(120).digits);
    }

    #[test]
    fn adding_duplicates_and_removing() {
        let mut list = Accounts::default();
        let uri = "otpauth://totp/ACME:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
        let id = list.add_uri(uri).unwrap();
        assert_eq!(list.add_uri(uri), Err(AddError::Duplicate));
        assert!(matches!(
            list.add_uri("otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP"),
            Err(AddError::Parse(ParseError::Hotp))
        ));
        assert_eq!(list.items()[0].title(), "ACME");
        assert!(!format!("{:?}", list.items()[0]).contains("secret:"), "Debug never shows the secret");
        assert!(list.remove(id) && !list.remove(id));
        assert_eq!(Accounts::demo(200).items().len(), 200);
        assert_eq!(Accounts::demo(3).items()[1].title(), "Forgejo");
    }

    #[test]
    fn edit_and_search() {
        let mut list = Accounts::default();
        let a = list.add_uri("otpauth://totp/ACME:jane?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP").unwrap();
        let b = list.add_uri("otpauth://totp/Forgejo:jane?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        let before = list.items()[0].code_at(1_800_000_000);
        list.edit(a, "  ACME Corp ", " jane@acme ").unwrap();
        assert_eq!(
            (list.items()[0].issuer.as_str(), list.items()[0].account.as_str()),
            ("ACME Corp", "jane@acme")
        );
        assert_eq!(list.items()[0].code_at(1_800_000_000), before, "renaming keeps the secret");
        assert_eq!(list.edit(a, "x", "  "), Err(EditError::EmptyName));
        assert_eq!(list.edit(99, "x", "y"), Err(EditError::Gone));
        assert_eq!(list.edit(a, &"x".repeat(2000), "y"), Err(EditError::TooLong));
        assert!(list.edit(b, "ACME Corp", "jane@acme").is_ok(), "same names, different secret: allowed");
        assert_eq!(list.matching("").len(), 2);
        assert_eq!(list.matching("acme").len(), 2);
        list.edit(b, "Forgejo", "jane").unwrap();
        assert_eq!(list.matching("FORGE").iter().map(|x| x.id).collect::<Vec<_>>(), vec![b]);
        assert_eq!(list.matching("@acme").len(), 1, "searches the account name too");
        assert_eq!(list.matching("nothing").len(), 0);
    }

    #[test]
    fn merging_skips_accounts_with_the_same_setup_key() {
        let mut here = Accounts::default();
        here.add_uri("otpauth://totp/GitHub:me?secret=JBSWY3DPEHPK3PXP").unwrap();
        let mut backup = Accounts::default();
        // The same key under another name: still a duplicate.
        backup.add_uri("otpauth://totp/GitHub%20Work:me?secret=JBSWY3DPEHPK3PXP").unwrap();
        backup.add_uri("otpauth://totp/Fernmail:ops?secret=KRSXG5CTMVRXEZLU").unwrap();
        backup.add_uri("otpauth://totp/Bank:me?secret=MFRGGZDFMZTWQ2LK").unwrap();

        assert_eq!(here.merge(&backup), Merged { added: 2, skipped: 1 });
        let titles: Vec<_> = here.items().iter().map(Account::title).collect();
        assert_eq!(titles, ["GitHub", "Fernmail", "Bank"], "the renamed duplicate keeps this phone's name");
        let ids: Vec<_> = here.items().iter().map(|a| a.id).collect();
        assert_eq!(ids, [1, 2, 3], "new ids, no clash with the backup's");
        assert_eq!(here.merge(&backup), Merged { added: 0, skipped: 3 }, "merging twice adds nothing");
    }

    #[test]
    fn websites_are_set_cleared_and_matched() {
        let mut list = Accounts::default();
        let gh = list.add_uri("otpauth://totp/GitHub:me?secret=JBSWY3DPEHPK3PXP").unwrap();
        let bank = list.add_uri("otpauth://totp/Bank:me?secret=KRSXG5CTMVRXEZLU").unwrap();
        assert_eq!(list.items()[0].website, "", "a new account has none");
        assert!(list.for_host("github.com").is_empty(), "no guessing from the service's name");

        list.set_website(gh, "https://www.GitHub.com/login").unwrap();
        assert_eq!(list.items()[0].website, "github.com");
        assert_eq!(list.for_host("gist.github.com").iter().map(|a| a.id).collect::<Vec<_>>(), [gh]);
        assert!(list.for_host("github.com.evil.example").is_empty(), "a look-alike domain gets nothing");

        assert_eq!(list.set_website(bank, "my bank"), Err(EditError::Website(InvalidWebsite)));
        assert_eq!(list.set_website(99, "x.com"), Err(EditError::Gone));
        assert_eq!(EditError::Website(InvalidWebsite).to_string(), "Enter a website like github.com.");
        list.set_website(gh, " ").unwrap();
        assert!(list.for_host("github.com").is_empty(), "empty clears it");
    }

    #[test]
    fn merging_skips_accounts_already_here_whole_websites_included() {
        let mut here = Accounts::default();
        let gh = here.add_uri("otpauth://totp/GitHub:me?secret=JBSWY3DPEHPK3PXP").unwrap();
        let fernmail = here.add_uri("otpauth://totp/Fernmail:ops?secret=KRSXG5CTMVRXEZLU").unwrap();
        here.set_website(fernmail, "fernmail.example").unwrap();
        let mut backup = Accounts::default();
        let gh_b = backup.add_uri("otpauth://totp/GitHub:me?secret=JBSWY3DPEHPK3PXP").unwrap();
        let fernmail_b = backup.add_uri("otpauth://totp/Fernmail:ops?secret=KRSXG5CTMVRXEZLU").unwrap();
        let bank_b = backup.add_uri("otpauth://totp/Bank:me?secret=MFRGGZDFMZTWQ2LK").unwrap();
        backup.set_website(gh_b, "github.com").unwrap();
        backup.set_website(fernmail_b, "old-fernmail.example").unwrap();
        backup.set_website(bank_b, "bank.example").unwrap();

        assert_eq!(here.merge(&backup), Merged { added: 1, skipped: 2 });
        let sites: Vec<_> = here.items().iter().map(|i| i.website.as_str()).collect();
        assert_eq!(sites, ["", "fernmail.example", "bank.example"], "DM13: already here means skipped whole");
        assert_eq!(here.items()[0].id, gh);
        assert_eq!(here.merge(&backup), Merged { added: 0, skipped: 3 });
    }
}
