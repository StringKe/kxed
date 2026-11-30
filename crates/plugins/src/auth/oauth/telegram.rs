use super::{OAuthError, OAuthIdentityProfile};
use kxed_core::{ExposeSecret, SecretString};
use ring::{digest, hmac};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use subtle::ConstantTimeEq;

/// Telegram Login Widget `auth_date` 允许的最大未来时钟偏移（60 秒），防止伪造远期时间戳绕过过期校验。
pub const TELEGRAM_MAX_FUTURE_SKEW: Duration = Duration::from_secs(60);

/// Telegram Login Widget 回调载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramLoginPayload {
    pub id: i64,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub photo_url: Option<String>,
    pub auth_date: i64,
    pub hash: String,
}

/// 按 Telegram Login Widget 官方规范验签并校验 `auth_date` 新鲜度：
/// 使用 `SHA-256(bot_token)` 作 HMAC-SHA256 密钥，对按字段名 ASCII 升序拼接（排除 `hash`）的 `key=value\n` 数据串计算摘要并做常量时间比较。
pub fn verify_telegram_login(
    bot_token: &SecretString,
    payload: &TelegramLoginPayload,
    max_age: Duration,
    now_unix: i64,
) -> Result<OAuthIdentityProfile, OAuthError> {
    if bot_token.expose_secret().is_empty() {
        return Err(OAuthError::invalid_config(
            "Telegram bot_token must not be empty",
        ));
    }
    if payload.id <= 0 {
        return Err(OAuthError::invalid_input(
            "Telegram user id must be positive",
        ));
    }
    validate_auth_date(payload.auth_date, max_age, now_unix)?;
    let mut provided = [0_u8; 32];
    const_hex::decode_to_slice(payload.hash.as_bytes(), &mut provided)
        .map_err(|_| OAuthError::InvalidSignature)?;
    let data_check = build_data_check_string(payload);
    let secret_key = digest::digest(&digest::SHA256, bot_token.expose_secret().as_bytes());
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, secret_key.as_ref());
    let expected = hmac::sign(&signing_key, data_check.as_bytes());
    if !bool::from(expected.as_ref().ct_eq(&provided)) {
        return Err(OAuthError::InvalidSignature);
    }
    Ok(to_profile(payload))
}

fn validate_auth_date(auth_date: i64, max_age: Duration, now_unix: i64) -> Result<(), OAuthError> {
    let max_future = TELEGRAM_MAX_FUTURE_SKEW.as_secs() as i64;
    if auth_date <= 0 || auth_date > now_unix.saturating_add(max_future) {
        return Err(OAuthError::AuthDateExpired);
    }
    let age = now_unix.saturating_sub(auth_date);
    if age > 0 && (age as u64) > max_age.as_secs() {
        return Err(OAuthError::AuthDateExpired);
    }
    Ok(())
}

fn build_data_check_string(payload: &TelegramLoginPayload) -> String {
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
    fields
        .into_iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn to_profile(payload: &TelegramLoginPayload) -> OAuthIdentityProfile {
    let display_name = match (payload.first_name.as_deref(), payload.last_name.as_deref()) {
        (Some(first), Some(last)) => {
            let joined = format!("{} {}", first.trim(), last.trim())
                .trim()
                .to_owned();
            (!joined.is_empty()).then_some(joined)
        }
        (Some(first), None) => {
            let trimmed = first.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        (None, Some(last)) => {
            let trimmed = last.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        (None, None) => None,
    };
    let mut raw = Map::new();
    raw.insert("id".to_owned(), Value::from(payload.id));
    raw.insert("auth_date".to_owned(), Value::from(payload.auth_date));
    if let Some(first_name) = &payload.first_name {
        raw.insert("first_name".to_owned(), Value::from(first_name.clone()));
    }
    if let Some(last_name) = &payload.last_name {
        raw.insert("last_name".to_owned(), Value::from(last_name.clone()));
    }
    if let Some(username) = &payload.username {
        raw.insert("username".to_owned(), Value::from(username.clone()));
    }
    if let Some(photo_url) = &payload.photo_url {
        raw.insert("photo_url".to_owned(), Value::from(photo_url.clone()));
    }
    OAuthIdentityProfile {
        provider: "telegram".to_owned(),
        external_sub: payload.id.to_string(),
        email: None,
        email_verified: false,
        display_name,
        username: payload.username.clone(),
        avatar_url: payload.photo_url.clone(),
        raw: Value::Object(raw),
    }
}
