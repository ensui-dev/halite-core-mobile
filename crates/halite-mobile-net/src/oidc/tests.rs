//! The sign-in flow against the fake Halite ID.

use super::*;
use crate::fake::{self, FakeSuite};

fn signed_in(id: &FakeSuite) -> (Provider, Session) {
    let config = fake::config();
    let provider = Provider::discover(id, &config).unwrap();
    let (url, pending) = begin(&provider, &config, id.now()).unwrap();
    let callback = id.authorize(&url).unwrap();
    let session = finish(id, &provider, &config, &pending, &callback, id.now()).unwrap();
    (provider, session)
}

#[test]
fn signs_in_with_pkce_and_names_the_person() {
    let id = FakeSuite::new();
    let (_, session) = signed_in(&id);
    assert_eq!(session.name, "owner");
    assert_eq!(session.subject, "user-1");
    assert!(!session.needs_refresh(id.now()));
    assert!(session.needs_refresh(id.now() + fake::ACCESS_LIFETIME - REFRESH_MARGIN));
    assert!(session.access_jti().is_some_and(|j| !j.is_empty()));
    assert!(!format!("{session:?}").contains(session.refresh_token.as_str()), "Debug hides the tokens");
}

#[test]
fn the_sign_in_url_carries_the_challenge_and_the_resource() {
    let id = FakeSuite::new();
    let config = fake::config();
    let provider = Provider::discover(&id, &config).unwrap();
    let (url, pending) = begin(&provider, &config, 0).unwrap();
    let pairs = form::parse_pairs(url.split_once('?').unwrap().1).unwrap();
    let field = |n: &str| pairs.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    assert_eq!(field("code_challenge_method"), Some("S256"));
    assert_eq!(field("resource"), Some("https://halite-cicd.fake"));
    assert_eq!(field("state"), Some(pending.state.as_str()));
    assert!(!url.contains(pending.verifier.as_str()), "the verifier stays in the app");
    let (_, again) = begin(&provider, &config, 0).unwrap();
    assert_ne!(again.state, pending.state, "fresh secrets every time");
}

#[test]
fn a_callback_from_another_sign_in_is_refused() {
    let id = FakeSuite::new();
    let config = fake::config();
    let provider = Provider::discover(&id, &config).unwrap();
    let (url, _first) = begin(&provider, &config, id.now()).unwrap();
    let (_, second) = begin(&provider, &config, id.now()).unwrap();
    let callback = id.authorize(&url).unwrap();
    assert_eq!(finish(&id, &provider, &config, &second, &callback, id.now()), Err(OidcError::BadCallback));

    let (_, pending) = begin(&provider, &config, id.now()).unwrap();
    for bad in ["", "https://evil.example/app/callback?code=x", &format!("{}x?state=y", config.redirect_uri)]
    {
        assert_eq!(
            finish(&id, &provider, &config, &pending, bad, id.now()),
            Err(OidcError::BadCallback),
            "{bad}"
        );
    }
}

#[test]
fn declining_and_waiting_too_long_are_reported() {
    let id = FakeSuite::new();
    let config = fake::config();
    let provider = Provider::discover(&id, &config).unwrap();

    id.deny_next();
    let (url, pending) = begin(&provider, &config, id.now()).unwrap();
    let callback = id.authorize(&url).unwrap();
    assert_eq!(
        finish(&id, &provider, &config, &pending, &callback, id.now()),
        Err(OidcError::Denied("You declined.".into()))
    );

    let (url, pending) = begin(&provider, &config, id.now()).unwrap();
    let callback = id.authorize(&url).unwrap();
    let late = id.now() + PENDING_LIFETIME + 1;
    assert_eq!(finish(&id, &provider, &config, &pending, &callback, late), Err(OidcError::Expired));
}

#[test]
fn a_code_works_once() {
    let id = FakeSuite::new();
    let config = fake::config();
    let provider = Provider::discover(&id, &config).unwrap();
    let (url, pending) = begin(&provider, &config, id.now()).unwrap();
    let callback = id.authorize(&url).unwrap();
    let session = finish(&id, &provider, &config, &pending, &callback, id.now()).unwrap();
    assert!(matches!(
        finish(&id, &provider, &config, &pending, &callback, id.now()),
        Err(OidcError::Denied(_))
    ));
    assert!(id.is_revoked(&session.refresh_token), "a reused code ends that sign-in");
}

#[test]
fn refreshing_rotates_and_reuse_signs_out() {
    let id = FakeSuite::new();
    let config = fake::config();
    let (provider, first) = signed_in(&id);
    id.advance(fake::ACCESS_LIFETIME);
    let second = refresh(&id, &provider, &config, &first, id.now()).unwrap();
    assert_ne!(second.refresh_token, first.refresh_token);
    assert_ne!(second.access_token, first.access_token);
    assert_eq!(second.name, "owner");
    assert!(!second.needs_refresh(id.now()));

    // The old refresh token again: someone copied it. Everything from that sign-in ends.
    assert_eq!(
        refresh(&id, &provider, &config, &first, id.now()),
        Err(OidcError::SignedOut(SignOutReason::Unknown))
    );
    assert_eq!(
        refresh(&id, &provider, &config, &second, id.now()),
        Err(OidcError::SignedOut(SignOutReason::Unknown))
    );
}

#[test]
fn revoking_signs_out() {
    let id = FakeSuite::new();
    let config = fake::config();
    let (provider, session) = signed_in(&id);
    revoke(&id, &provider, &config, &session).unwrap();
    assert_eq!(
        refresh(&id, &provider, &config, &session, id.now()),
        Err(OidcError::SignedOut(SignOutReason::Unknown))
    );

    let (provider, session) = signed_in(&id);
    id.revoke_everything();
    assert_eq!(
        refresh(&id, &provider, &config, &session, id.now()),
        Err(OidcError::SignedOut(SignOutReason::Unknown))
    );
}

#[test]
fn a_refused_refresh_says_why() {
    let config = fake::config();
    for (sent, reason) in [
        ("password_changed", SignOutReason::PasswordChanged),
        ("authenticator_changed", SignOutReason::AuthenticatorChanged),
        ("signed_out_elsewhere", SignOutReason::SignedOutElsewhere),
        ("account_reset", SignOutReason::AccountReset),
        ("account_disabled", SignOutReason::AccountDisabled),
        ("session_expired", SignOutReason::SessionExpired),
        ("revoked_by_app", SignOutReason::RevokedByApp),
        ("something_new", SignOutReason::Unknown),
    ] {
        let id = FakeSuite::new();
        let (provider, session) = signed_in(&id);
        id.revoke_everything_because(sent);
        assert_eq!(refresh(&id, &provider, &config, &session, id.now()), Err(OidcError::SignedOut(reason)));
    }
}

#[test]
fn reasons_parse_and_default_to_unknown() {
    assert_eq!(SignOutReason::parse(Some("password_changed")), SignOutReason::PasswordChanged);
    assert_eq!(SignOutReason::parse(None), SignOutReason::Unknown);
    assert_eq!(SignOutReason::parse(Some("")), SignOutReason::Unknown);
}

#[test]
fn the_id_token_must_be_for_this_app_and_this_sign_in() {
    let id = FakeSuite::new();
    let config = fake::config();
    let provider = Provider::discover(&id, &config).unwrap();
    let signer = fake::Signer::new("other");
    let foreign = Provider { keys: jose::Keys::from_jwks(&signer.jwks()), ..provider.clone() };
    let now = id.now();
    let good = serde_json::json!({"iss": fake::ISSUER, "sub": "u", "aud": "halite-cicd-android", "exp": now + 60, "iat": now, "nonce": "n"});
    let check = |claims: &Value, nonce| check_id_token(&signer.sign(claims), &foreign, &config, nonce, now);
    assert!(check(&good, Some("n")).is_ok());
    assert!(check(&good, Some("other")).is_err(), "nonce");
    for (field, value) in [
        ("iss", serde_json::json!("https://evil.example")),
        ("aud", serde_json::json!("another-app")),
        ("aud", serde_json::json!(["halite-cicd-android", "another-app"])),
        ("exp", serde_json::json!(now - SKEW - 1)),
        ("iat", serde_json::json!(now + SKEW + 1)),
        ("sub", serde_json::json!("")),
    ] {
        let mut claims = good.clone();
        claims[field] = value;
        assert!(check(&claims, Some("n")).is_err(), "{field}");
    }
    assert!(check_id_token(&signer.sign(&good), &provider, &config, Some("n"), now).is_err(), "unknown key");
}

#[test]
fn discovery_must_name_the_issuer() {
    let id = FakeSuite::new();
    let mut config = fake::config();
    config.issuer = format!("{}/", fake::ISSUER);
    assert!(matches!(Provider::discover(&id, &config), Err(OidcError::Server(_))));
}

#[test]
fn a_session_survives_being_stored() {
    let id = FakeSuite::new();
    let (_, session) = signed_in(&id);
    assert_eq!(Session::from_bytes(&session.to_bytes()), Some(session));
    assert_eq!(Session::from_bytes(b"{}"), None);
}

#[test]
fn each_app_has_its_own_app_link() {
    let c = Config::cicd_android();
    assert_eq!(c.client_id, "halite-cicd-android");
    assert_eq!(c.redirect_uri, "https://halite-id.ensui.dev/app/cicd/callback");
    assert_eq!(c.resource, "https://halite-cicd.ensui.dev");
    assert_eq!(
        Config::for_app("halite-id-android", "id", "x").redirect_uri,
        "https://halite-id.ensui.dev/app/id/callback"
    );
}
