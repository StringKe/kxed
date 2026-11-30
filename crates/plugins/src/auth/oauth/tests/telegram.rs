use crate::auth::oauth::{
    verify_telegram_login, OAuthError, TelegramLoginPayload, TELEGRAM_MAX_FUTURE_SKEW,
};
use kxed_core::{ExposeSecret, SecretString};
use ring::{digest, hmac};
use std::collections::BTreeMap;
use std::time::Duration;

fn sign_telegram(bot_token: &SecretString, payload: &TelegramLoginPayload) -> String {
    let mut fields: BTreeMap<&str, String> = BTreeMap::new();
    fields.insert("auth_date", payload.auth_date.to_string());
    fields.insert("id", payload.id.to_string());
    if let Some(first_name) = &payload.first_name {
        fields.insert("first_name", first_name.clone());
    }
    if let Some(last_name) = &payload.last_name {
        fields.insert("last_name", last_name.clone());
    }
    if let Some(photo_url) = &payload.photo_url {
        fields.insert("photo_url", photo_url.clone());
    }
    if let Some(username) = &payload.username {
        fields.insert("username", username.clone());
    }
    let data_check = fields
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let secret = digest::digest(&digest::SHA256, bot_token.expose_secret().as_bytes());
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_ref());
    const_hex::encode(hmac::sign(&key, data_check.as_bytes()).as_ref())
}

fn sample_payload(bot_token: &SecretString, auth_date: i64) -> TelegramLoginPayload {
    let mut payload = TelegramLoginPayload {
        id: 77889900,
        first_name: Some("Ada".to_owned()),
        last_name: Some("Lovelace".to_owned()),
        username: Some("ada_dev".to_owned()),
        photo_url: Some("https://t.me/i/userpic/320/ada.jpg".to_owned()),
        auth_date,
        hash: String::new(),
    };
    payload.hash = sign_telegram(bot_token, &payload);
    payload
}

#[test]
fn valid_telegram_login_verifies_and_produces_profile_without_hash() {
    let bot_token = SecretString::from("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11");
    let now = 1_760_000_000_i64;
    let payload = sample_payload(&bot_token, now - 15);

    let profile =
        verify_telegram_login(&bot_token, &payload, Duration::from_secs(300), now).unwrap();
    assert_eq!(profile.provider, "telegram");
    assert_eq!(profile.external_sub, "77889900");
    assert_eq!(profile.display_name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(profile.username.as_deref(), Some("ada_dev"));
    assert_eq!(
        profile.avatar_url.as_deref(),
        Some("https://t.me/i/userpic/320/ada.jpg")
    );
    assert_eq!(profile.email, None);
    assert!(!profile.email_verified);
    assert!(profile.raw.get("hash").is_none());
}

#[test]
fn telegram_login_rejects_single_byte_tampering_and_wrong_bot_token() {
    let bot_token = SecretString::from("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11");
    let now = 1_760_000_000_i64;
    let payload = sample_payload(&bot_token, now - 5);

    let mut tampered_name = payload.clone();
    tampered_name.first_name = Some("Adb".to_owned());
    assert!(matches!(
        verify_telegram_login(&bot_token, &tampered_name, Duration::from_secs(300), now),
        Err(OAuthError::InvalidSignature)
    ));

    let mut tampered_hash = payload.clone();
    let flipped = if tampered_hash.hash.starts_with('0') {
        '1'
    } else {
        '0'
    };
    tampered_hash.hash.replace_range(0..1, &flipped.to_string());
    assert!(matches!(
        verify_telegram_login(&bot_token, &tampered_hash, Duration::from_secs(300), now),
        Err(OAuthError::InvalidSignature)
    ));

    let other_bot = SecretString::from("999999:OTHER-BOT-TOKEN");
    assert!(matches!(
        verify_telegram_login(&other_bot, &payload, Duration::from_secs(300), now),
        Err(OAuthError::InvalidSignature)
    ));
}

#[test]
fn telegram_login_rejects_expired_and_far_future_auth_date() {
    let bot_token = SecretString::from("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11");
    let now = 1_760_000_000_i64;
    let max_age = Duration::from_secs(300);

    let expired = sample_payload(&bot_token, now - 301);
    assert!(matches!(
        verify_telegram_login(&bot_token, &expired, max_age, now),
        Err(OAuthError::AuthDateExpired)
    ));

    let far_future = sample_payload(
        &bot_token,
        now + TELEGRAM_MAX_FUTURE_SKEW.as_secs() as i64 + 1,
    );
    assert!(matches!(
        verify_telegram_login(&bot_token, &far_future, max_age, now),
        Err(OAuthError::AuthDateExpired)
    ));

    let slight_future = sample_payload(&bot_token, now + 30);
    assert!(verify_telegram_login(&bot_token, &slight_future, max_age, now).is_ok());
}
