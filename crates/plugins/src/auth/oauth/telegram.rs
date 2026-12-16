use super::{OAuthError, OAuthIdentityProfile};
use kxed_core::{ExposeSecret, SecretString};
use ring::{digest, hmac};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use subtle::ConstantTimeEq;

/// Telegram Login Widget 与 Mini App `auth_date` 允许的最大未来时钟偏移（60 秒），防止伪造远期时间戳绕过过期校验。
pub const TELEGRAM_MAX_FUTURE_SKEW: Duration = Duration::from_secs(60);

const MAX_MINI_APP_INIT_DATA_BYTES: usize = 16 * 1024;
const MINI_APP_SECRET_KEY_DOMAIN: &[u8] = b"WebAppData";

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

/// Telegram Mini App `initData` 中 `user` JSON 对象反序列化结果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramMiniAppUser {
    pub id: i64,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub language_code: Option<String>,
    #[serde(default)]
    pub is_premium: Option<bool>,
    #[serde(default)]
    pub allows_write_to_pm: Option<bool>,
    #[serde(default)]
    pub photo_url: Option<String>,
}

/// 经 `HMAC-SHA256("WebAppData", bot_token)` 验签通过的 Telegram Mini App `initData` 载荷（已剥离 `hash`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramMiniAppData {
    pub user: TelegramMiniAppUser,
    pub auth_date: i64,
    pub query_id: Option<String>,
    pub start_param: Option<String>,
    pub chat_type: Option<String>,
    pub chat_instance: Option<String>,
    pub fields: BTreeMap<String, String>,
}

impl TelegramMiniAppData {
    /// 转换为统一的外部身份画像，与 [`verify_telegram_login`] 共享 `provider = "telegram"` 与 `external_sub = user.id`。
    pub fn to_identity_profile(&self) -> OAuthIdentityProfile {
        let display_name = join_display_name(
            self.user.first_name.as_deref(),
            self.user.last_name.as_deref(),
        );
        let mut raw = Map::new();
        raw.insert("auth_date".to_owned(), Value::from(self.auth_date));
        if let Ok(user_val) = serde_json::to_value(&self.user) {
            raw.insert("user".to_owned(), user_val);
        }
        if let Some(query_id) = &self.query_id {
            raw.insert("query_id".to_owned(), Value::from(query_id.clone()));
        }
        if let Some(start_param) = &self.start_param {
            raw.insert("start_param".to_owned(), Value::from(start_param.clone()));
        }
        if let Some(chat_type) = &self.chat_type {
            raw.insert("chat_type".to_owned(), Value::from(chat_type.clone()));
        }
        if let Some(chat_instance) = &self.chat_instance {
            raw.insert(
                "chat_instance".to_owned(),
                Value::from(chat_instance.clone()),
            );
        }
        OAuthIdentityProfile {
            provider: "telegram".to_owned(),
            external_sub: self.user.id.to_string(),
            email: None,
            email_verified: false,
            display_name,
            username: self.user.username.clone(),
            avatar_url: self.user.photo_url.clone(),
            raw: Value::Object(raw),
        }
    }

    pub fn into_identity_profile(self) -> OAuthIdentityProfile {
        self.to_identity_profile()
    }
}

/// 按 Telegram Login Widget 官方规范验签并校验 `auth_date` 新鲜度：
/// 使用 `SHA-256(bot_token)` 作 HMAC-SHA256 密钥，对按字段名升序拼接的 `key=value\n` 数据串做常量时间校验。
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
    let provided = decode_hex_hash(&payload.hash)?;
    let data_check = build_login_data_check_string(payload);
    let secret_key = digest::digest(&digest::SHA256, bot_token.expose_secret().as_bytes());
    verify_hmac_sha256(secret_key.as_ref(), data_check.as_bytes(), &provided)?;
    Ok(login_to_profile(payload))
}

/// 按 Telegram Mini App 官方规范验签原始 `initData` 查询串并返回统一外部身份画像。
pub fn verify_telegram_mini_app_init_data(
    bot_token: &SecretString,
    init_data: &str,
    max_age: Duration,
    now_unix: i64,
) -> Result<OAuthIdentityProfile, OAuthError> {
    verify_telegram_mini_app_data(bot_token, init_data, max_age, now_unix)
        .map(TelegramMiniAppData::into_identity_profile)
}

/// 按 Telegram Mini App 官方规范使用 `HMAC-SHA256("WebAppData", bot_token)` 验签 `initData` 并返回完整结构化载荷。
pub fn verify_telegram_mini_app_data(
    bot_token: &SecretString,
    init_data: &str,
    max_age: Duration,
    now_unix: i64,
) -> Result<TelegramMiniAppData, OAuthError> {
    if bot_token.expose_secret().is_empty() {
        return Err(OAuthError::invalid_config(
            "Telegram bot_token must not be empty",
        ));
    }
    if init_data.trim().is_empty() || init_data.len() > MAX_MINI_APP_INIT_DATA_BYTES {
        return Err(OAuthError::invalid_input(
            "Telegram initData is empty or exceeds size limit",
        ));
    }
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    let mut hash: Option<String> = None;
    for (key, value) in form_urlencoded::parse(init_data.as_bytes()) {
        if key.is_empty() {
            return Err(OAuthError::invalid_input(
                "Telegram initData contains empty field key",
            ));
        }
        if key == "hash" {
            if hash.replace(value.into_owned()).is_some() {
                return Err(OAuthError::invalid_input(
                    "Telegram initData contains duplicate hash field",
                ));
            }
            continue;
        }
        if fields
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(OAuthError::invalid_input(
                "Telegram initData contains duplicate parameter key",
            ));
        }
    }
    let provided = decode_hex_hash(hash.as_deref().ok_or(OAuthError::InvalidSignature)?)?;
    let auth_date: i64 = fields
        .get("auth_date")
        .ok_or_else(|| OAuthError::invalid_input("Telegram initData missing auth_date"))?
        .parse()
        .map_err(|_| OAuthError::invalid_input("Telegram initData auth_date must be an integer"))?;
    validate_auth_date(auth_date, max_age, now_unix)?;
    let data_check = fields
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let domain_key = hmac::Key::new(hmac::HMAC_SHA256, MINI_APP_SECRET_KEY_DOMAIN);
    let secret_key = hmac::sign(&domain_key, bot_token.expose_secret().as_bytes());
    verify_hmac_sha256(secret_key.as_ref(), data_check.as_bytes(), &provided)?;

    // 签名验证通过后再解析 user JSON，避免对未认证输入执行复杂反序列化。
    let raw_user = fields
        .get("user")
        .ok_or_else(|| OAuthError::invalid_input("Telegram initData missing user field"))?;
    let user: TelegramMiniAppUser = serde_json::from_str(raw_user)
        .map_err(|_| OAuthError::invalid_input("Telegram initData user field is invalid JSON"))?;
    if user.id <= 0 {
        return Err(OAuthError::invalid_input(
            "Telegram user id must be positive",
        ));
    }
    Ok(TelegramMiniAppData {
        user,
        auth_date,
        query_id: fields.get("query_id").cloned(),
        start_param: fields.get("start_param").cloned(),
        chat_type: fields.get("chat_type").cloned(),
        chat_instance: fields.get("chat_instance").cloned(),
        fields,
    })
}

fn decode_hex_hash(hash: &str) -> Result<[u8; 32], OAuthError> {
    let mut provided = [0_u8; 32];
    const_hex::decode_to_slice(hash.as_bytes(), &mut provided)
        .map_err(|_| OAuthError::InvalidSignature)?;
    Ok(provided)
}

fn verify_hmac_sha256(
    secret_key: &[u8],
    message: &[u8],
    provided: &[u8; 32],
) -> Result<(), OAuthError> {
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, secret_key);
    let expected = hmac::sign(&signing_key, message);
    if !bool::from(expected.as_ref().ct_eq(provided)) {
        return Err(OAuthError::InvalidSignature);
    }
    Ok(())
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

fn build_login_data_check_string(payload: &TelegramLoginPayload) -> String {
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

fn join_display_name(first_name: Option<&str>, last_name: Option<&str>) -> Option<String> {
    match (first_name, last_name) {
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
    }
}

fn login_to_profile(payload: &TelegramLoginPayload) -> OAuthIdentityProfile {
    let display_name = join_display_name(
        payload.first_name.as_deref(),
        payload.last_name.as_deref(),
    );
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
