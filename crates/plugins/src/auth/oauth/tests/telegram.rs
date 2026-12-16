use crate::auth::oauth::{
    verify_telegram_login, verify_telegram_mini_app_data, verify_telegram_mini_app_init_data,
    OAuthError, TelegramLoginPayload, TELEGRAM_MAX_FUTURE_SKEW,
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

fn sign_mini_app_init_data(bot_token: &SecretString, fields: &[(&str, &str)]) -> String {
    let sorted: BTreeMap<&str, &str> = fields.iter().copied().collect();
    let data_check = sorted
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n");
    let domain_key = hmac::Key::new(hmac::HMAC_SHA256, b"WebAppData");
    let secret = hmac::sign(&domain_key, bot_token.expose_secret().as_bytes());
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_ref());
    let hash = const_hex::encode(hmac::sign(&key, data_check.as_bytes()).as_ref());

    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (k, v) in fields {
        serializer.append_pair(k, v);
    }
    serializer.append_pair("hash", &hash);
    serializer.finish()
}

#[test]
fn valid_telegram_mini_app_init_data_verifies_and_extracts_user_and_start_param() {
    let bot_token = SecretString::from("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11");
    let now = 1_760_000_000_i64;
    let auth_date = (now - 20).to_string();
    let user_json = r#"{"id":279058397,"first_name":"Vladislav","last_name":"Kibenko","username":"vdkfrost","language_code":"ru","is_premium":true,"photo_url":"https://t.me/i/userpic/320/vdk.jpg"}"#;
    let init_data = sign_mini_app_init_data(
        &bot_token,
        &[
            ("query_id", "AAHdF6IQAAAAAN0XohDhrOrc"),
            ("user", user_json),
            ("auth_date", &auth_date),
            ("start_param", "ref_7play_br"),
        ],
    );

    let data =
        verify_telegram_mini_app_data(&bot_token, &init_data, Duration::from_secs(300), now)
            .unwrap();
    assert_eq!(data.user.id, 279_058_397);
    assert_eq!(data.user.language_code.as_deref(), Some("ru"));
    assert_eq!(data.user.is_premium, Some(true));
    assert_eq!(data.start_param.as_deref(), Some("ref_7play_br"));
    assert_eq!(data.query_id.as_deref(), Some("AAHdF6IQAAAAAN0XohDhrOrc"));

    let profile =
        verify_telegram_mini_app_init_data(&bot_token, &init_data, Duration::from_secs(300), now)
            .unwrap();
    assert_eq!(profile.provider, "telegram");
    assert_eq!(profile.external_sub, "279058397");
    assert_eq!(profile.display_name.as_deref(), Some("Vladislav Kibenko"));
    assert_eq!(profile.username.as_deref(), Some("vdkfrost"));
    assert_eq!(
        profile.avatar_url.as_deref(),
        Some("https://t.me/i/userpic/320/vdk.jpg")
    );
    assert!(profile.raw.get("hash").is_none());
}

#[test]
fn telegram_mini_app_init_data_rejects_tampering_duplicate_keys_and_expired_auth_date() {
    let bot_token = SecretString::from("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11");
    let now = 1_760_000_000_i64;
    let auth_date = (now - 10).to_string();
    let user_json = r#"{"id":42,"first_name":"Bob"}"#;
    let init_data = sign_mini_app_init_data(
        &bot_token,
        &[
            ("user", user_json),
            ("auth_date", &auth_date),
            ("start_param", "camp_a"),
        ],
    );

    // 篡改参数内容必须触发 InvalidSignature。
    let tampered = init_data.replace("camp_a", "camp_b");
    assert!(matches!(
        verify_telegram_mini_app_init_data(&bot_token, &tampered, Duration::from_secs(300), now),
        Err(OAuthError::InvalidSignature)
    ));

    // 使用不同 bot_token 必须触发 InvalidSignature。
    let other_bot = SecretString::from("999999:OTHER-BOT");
    assert!(matches!(
        verify_telegram_mini_app_init_data(&other_bot, &init_data, Duration::from_secs(300), now),
        Err(OAuthError::InvalidSignature)
    ));

    // 重复参数键必须被拒绝防参数走私。
    let dup = format!("{init_data}&start_param=camp_evil");
    assert!(matches!(
        verify_telegram_mini_app_init_data(&bot_token, &dup, Duration::from_secs(300), now),
        Err(OAuthError::InvalidInput { .. })
    ));

    // 过期 auth_date 返回 AuthDateExpired。
    let expired_date = (now - 301).to_string();
    let expired = sign_mini_app_init_data(
        &bot_token,
        &[("user", user_json), ("auth_date", &expired_date)],
    );
    assert!(matches!(
        verify_telegram_mini_app_init_data(&bot_token, &expired, Duration::from_secs(300), now),
        Err(OAuthError::AuthDateExpired)
    ));
}
