use super::key::{mac_matches, AppKey, AppKeyRing, MacInput};
use crate::{AppErr, CallFailure, FailureClass};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

const TOKEN_VERSION: u8 = 1;
const TOKEN_HEADER_BYTES: usize = 1 + 8;
const TOKEN_DOMAIN: &str = "kxed signed token v1";
pub(super) const MAX_TOKEN_BYTES: usize = 16_384;

/// 签名 URL 与签名 token：只防篡改不保密，内容对持有者可见，需要保密时用 [`super::Crypto`]。
/// 当前 `app.key` 签发，`app.previous_keys` 里的轮换前密钥签发的仍可验证。
#[derive(Clone, Debug)]
pub struct Signer {
    pub(super) keys: AppKeyRing,
    pub(super) base_url: Option<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignatureError {
    /// 缺少签名、格式不对、被篡改、用途不同，或签发它的密钥已移出配置。
    Invalid,
    /// 签名有效但已过期。
    Expired,
    /// 签名有效，载荷不能按请求的类型解码。
    Payload(String),
    /// 输入不能签名：URL 不是 `/` 开头的路径，或已带保留参数 `signature`、`expires`；载荷不能序列化。
    Unsignable(String),
}

impl fmt::Display for SignatureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => formatter.write_str("invalid signature"),
            Self::Expired => formatter.write_str("signature expired"),
            Self::Payload(error) => write!(formatter, "signed payload cannot be decoded: {error}"),
            Self::Unsignable(reason) => write!(formatter, "cannot sign: {reason}"),
        }
    }
}

impl std::error::Error for SignatureError {}

impl CallFailure for SignatureError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unsignable(_) => "signature_unsignable",
            _ => "signature_invalid",
        }
    }

    fn class(&self) -> FailureClass {
        FailureClass::Settled
    }
}

/// 无效、过期与载荷类型不符都是 403、code `signature_invalid`，不告诉调用方是哪一种；签发侧的失败是 500。
impl From<SignatureError> for AppErr {
    #[track_caller]
    fn from(error: SignatureError) -> Self {
        match error {
            SignatureError::Unsignable(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
            _ => AppErr::new(crate::StatusCode::FORBIDDEN, "invalid signature")
                .with_code(error.code())
                .with_failure(&error),
        }
    }
}

impl Signer {
    pub fn new(key: AppKey) -> Self {
        Self {
            keys: AppKeyRing::new(key, None),
            base_url: None,
        }
    }

    /// 追加一把只用于验证的轮换前密钥，对应配置 `app.previous_keys`。
    #[must_use]
    pub fn with_previous(self, key: AppKey) -> Self {
        Self {
            keys: self.keys.with_previous(key),
            ..self
        }
    }

    /// `sign_url` 输出的绝对地址前缀，对应配置 `app.url`。
    #[must_use]
    pub fn with_base_url(self, url: impl Into<Arc<str>>) -> Self {
        let url: Arc<str> = url.into();
        Self {
            base_url: Some(url.trim_end_matches('/').into()),
            ..self
        }
    }

    pub(super) fn from_keyring(keys: AppKeyRing, base_url: Option<&str>) -> Self {
        Self {
            keys,
            base_url: base_url.map(Arc::from),
        }
    }

    /// 签发 `ttl` 后过期的 token：`purpose` 区分用途，邀请链接的 token 不能拿去重置密码。过期时间精确到秒，`ttl` 不足一秒的部分向上取整。
    pub fn sign_token<T: Serialize + ?Sized>(
        &self,
        purpose: &str,
        payload: &T,
        ttl: Duration,
    ) -> Result<String, SignatureError> {
        let expires = expires_after(ttl);
        let json = serde_json::to_vec(payload)
            .map_err(|error| SignatureError::Unsignable(error.to_string()))?;
        let mut body = Vec::with_capacity(TOKEN_HEADER_BYTES + json.len());
        body.push(TOKEN_VERSION);
        body.extend_from_slice(&expires.to_be_bytes());
        body.extend_from_slice(&json);
        let mac = token_mac(self.keys.current(), purpose, &body);
        Ok(format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(&body),
            URL_SAFE_NO_PAD.encode(mac.as_bytes())
        ))
    }

    pub fn verify_token<T: DeserializeOwned>(
        &self,
        purpose: &str,
        token: &str,
    ) -> Result<T, SignatureError> {
        self.verify_token_at(purpose, token, unix_now())
    }

    pub(super) fn verify_token_at<T: DeserializeOwned>(
        &self,
        purpose: &str,
        token: &str,
        now: u64,
    ) -> Result<T, SignatureError> {
        if token.len() > MAX_TOKEN_BYTES {
            return Err(SignatureError::Invalid);
        }
        let (body, mac) = token.split_once('.').ok_or(SignatureError::Invalid)?;
        let body = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| SignatureError::Invalid)?;
        let mac = URL_SAFE_NO_PAD
            .decode(mac)
            .map_err(|_| SignatureError::Invalid)?;
        if !self
            .keys
            .all()
            .iter()
            .any(|key| mac_matches(&token_mac(key, purpose, &body), &mac))
        {
            return Err(SignatureError::Invalid);
        }
        if body.len() < TOKEN_HEADER_BYTES || body[0] != TOKEN_VERSION {
            return Err(SignatureError::Invalid);
        }
        let mut expires = [0; 8];
        expires.copy_from_slice(&body[1..TOKEN_HEADER_BYTES]);
        if u64::from_be_bytes(expires) <= now {
            return Err(SignatureError::Expired);
        }
        serde_json::from_slice(&body[TOKEN_HEADER_BYTES..])
            .map_err(|error| SignatureError::Payload(error.to_string()))
    }
}

fn token_mac(key: &AppKey, purpose: &str, body: &[u8]) -> blake3::Hash {
    MacInput::new(key, TOKEN_DOMAIN)
        .field(purpose.as_bytes())
        .field(body)
        .finish()
}

/// 过期判定是 `expires <= now`，按整秒截断会让不足一秒的 ttl 签出来就过期，所以向上取整。
pub(super) fn expires_after(ttl: Duration) -> u64 {
    let whole = ttl
        .as_secs()
        .saturating_add(u64::from(ttl.subsec_nanos() > 0));
    unix_now().saturating_add(whole)
}

pub(super) fn unix_now() -> u64 {
    crate::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
