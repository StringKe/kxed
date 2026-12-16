use super::notification::{
    DeclarativeWebPushNotification, WebPushNotification, DECLARATIVE_WEBPUSH_CONTENT_TYPE,
    DEFAULT_WEBPUSH_CONTENT_TYPE,
};
use super::WebPushError;
use kxed_utils::codec::{decode_base64_flexible, decode_base64_url, encode_base64_url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

/// RFC 8291 第 4 节推荐的单条 Web Push 明文上限（86B 头 + 1B 分隔符 + 16B 标签 + 3993B 明文 = 4096B）。
pub const MAX_WEBPUSH_PAYLOAD_BYTES: usize = 3_993;
const MAX_TOPIC_BYTES: usize = 32;

/// RFC 8030 第 5.3 节定义的推送紧急程度请求头取值。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WebPushUrgency {
    VeryLow,
    Low,
    Normal,
    High,
}

impl WebPushUrgency {
    pub fn as_header_value(self) -> &'static str {
        match self {
            Self::VeryLow => "very-low",
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }
}

/// 浏览器 `PushSubscription.toJSON()` 对应的客户端订阅凭据。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebPushSubscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

pub(super) struct ValidatedSubscription {
    pub(super) endpoint: Url,
    pub(super) p256dh: [u8; 65],
    pub(super) auth: [u8; 16],
}

impl WebPushSubscription {
    pub fn new(
        endpoint: impl Into<String>,
        p256dh: impl Into<String>,
        auth: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            p256dh: p256dh.into(),
            auth: auth.into(),
        }
    }

    pub(super) fn validate(
        &self,
        allow_insecure_http: bool,
    ) -> Result<ValidatedSubscription, WebPushError> {
        let endpoint = validate_endpoint(&self.endpoint, allow_insecure_http)?;
        let p256dh_vec = decode_url_base64(&self.p256dh, "p256dh")?;
        if p256dh_vec.len() != 65 || p256dh_vec[0] != 0x04 {
            return Err(WebPushError::InvalidSubscription(
                "subscription p256dh must be a 65-byte uncompressed P-256 public key".to_owned(),
            ));
        }
        let mut p256dh = [0u8; 65];
        p256dh.copy_from_slice(&p256dh_vec);

        let auth_vec = decode_url_base64(&self.auth, "auth")?;
        if auth_vec.len() != 16 {
            return Err(WebPushError::InvalidSubscription(
                "subscription auth secret must be 16 bytes".to_owned(),
            ));
        }
        let mut auth = [0u8; 16];
        auth.copy_from_slice(&auth_vec);

        Ok(ValidatedSubscription {
            endpoint,
            p256dh,
            auth,
        })
    }
}

/// `WebPushChannel` 从 `Notification::to_channel` 消费的标准 JSON 载荷；业务侧可直接构造并调用 [`Self::to_value`]。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebPushMessage {
    pub subscription: WebPushSubscription,
    /// UTF-8 文本或 JSON 字符串载荷，与 `payload_base64` 二选一；均省略时发送空体通知。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// 任意二进制载荷的 Base64 编码，与 `payload` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_base64: Option<String>,
    /// RFC 8030 `TTL`（秒）；省略时回退 `WebPushConfig::default_ttl`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<u32>,
    /// RFC 8030 `Topic`（1..=32 字节 URL-safe Base64 字符），用于替换尚未投递的同类旧消息。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// RFC 8030 `Urgency` 提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urgency: Option<WebPushUrgency>,
    /// 加密载荷的 `Content-Type`；省略时默认 `application/octet-stream`，Declarative Web Push 使用 `application/notification+json`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// 可选的动态凭据路由键；省略时沿用通道静态默认凭据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_key: Option<String>,
}

impl WebPushMessage {
    /// 构造不带加密正文的空载荷 Web Push 消息（也可继续链式设置文本、JSON 或字节载荷）。
    pub fn new(subscription: WebPushSubscription) -> Self {
        Self {
            subscription,
            payload: None,
            payload_base64: None,
            ttl: None,
            topic: None,
            urgency: None,
            content_type: None,
            credential_key: None,
        }
    }

    pub fn text(subscription: WebPushSubscription, body: impl Into<String>) -> Self {
        Self {
            payload: Some(body.into()),
            ..Self::new(subscription)
        }
    }

    pub fn json(subscription: WebPushSubscription, body: &Value) -> Self {
        Self {
            payload: Some(body.to_string()),
            ..Self::new(subscription)
        }
    }

    pub fn bytes(subscription: WebPushSubscription, body: impl AsRef<[u8]>) -> Self {
        Self {
            payload_base64: Some(encode_base64_url(body.as_ref())),
            ..Self::new(subscription)
        }
    }

    /// 以结构化 `WebPushNotification` 构造面向 Service Worker 的推送消息。
    pub fn notification(
        subscription: WebPushSubscription,
        notification: &WebPushNotification,
    ) -> Self {
        Self::json(subscription, &notification.to_value())
    }

    /// 按 W3C / Safari 18.4+ Declarative Web Push（8030）规范填充展示载荷并设置 `Content-Type: application/notification+json`。
    #[must_use]
    pub fn declarative(mut self, notification: DeclarativeWebPushNotification) -> Self {
        self.payload = Some(notification.to_value().to_string());
        self.payload_base64 = None;
        self.content_type = Some(DECLARATIVE_WEBPUSH_CONTENT_TYPE.to_owned());
        self
    }

    #[must_use]
    pub fn content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    #[must_use]
    pub fn credential_key(mut self, key: impl Into<String>) -> Self {
        self.credential_key = Some(key.into());
        self
    }

    #[must_use]
    pub fn ttl(mut self, ttl: u32) -> Self {
        self.ttl = Some(ttl);
        self
    }

    #[must_use]
    pub fn topic(mut self, topic: impl Into<String>) -> Self {
        self.topic = Some(topic.into());
        self
    }

    #[must_use]
    pub fn urgency(mut self, urgency: WebPushUrgency) -> Self {
        self.urgency = Some(urgency);
        self
    }

    /// 编码为 `serde_json::Value`，供 `Notification::to_channel` 直接返回。
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("WebPushMessage is always JSON serializable")
    }

    pub(super) fn resolve_payload(&self) -> Result<Option<Vec<u8>>, WebPushError> {
        let bytes = match (&self.payload, &self.payload_base64) {
            (Some(_), Some(_)) => {
                return Err(WebPushError::InvalidRequest(
                    "web push message cannot set both `payload` and `payload_base64`".to_owned(),
                ));
            }
            (Some(text), None) => Some(text.as_bytes().to_vec()),
            (None, Some(encoded)) => {
                let decoded = decode_base64_flexible(encoded).map_err(|_| {
                    WebPushError::InvalidRequest(
                        "web push `payload_base64` is not valid base64".to_owned(),
                    )
                })?;
                Some(decoded)
            }
            (None, None) => None,
        };
        if let Some(ref data) = bytes {
            if data.len() > MAX_WEBPUSH_PAYLOAD_BYTES {
                return Err(WebPushError::PayloadTooLarge {
                    size: data.len(),
                    limit: MAX_WEBPUSH_PAYLOAD_BYTES,
                });
            }
        }
        Ok(bytes)
    }

    pub(super) fn validate_topic(&self) -> Result<Option<&str>, WebPushError> {
        let Some(topic) = self.topic.as_deref() else {
            return Ok(None);
        };
        let valid = !topic.is_empty()
            && topic.len() <= MAX_TOPIC_BYTES
            && topic
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !valid {
            return Err(WebPushError::InvalidRequest(
                "web push topic must be 1..=32 URL-safe base64 characters".to_owned(),
            ));
        }
        Ok(Some(topic))
    }

    pub(super) fn resolve_content_type(&self) -> Result<&str, WebPushError> {
        let Some(raw) = self.content_type.as_deref() else {
            return Ok(DEFAULT_WEBPUSH_CONTENT_TYPE);
        };
        let trimmed = raw.trim();
        let valid = !trimmed.is_empty()
            && trimmed.len() <= 128
            && trimmed
                .bytes()
                .all(|b| b.is_ascii() && !b.is_ascii_control());
        if !valid {
            return Err(WebPushError::InvalidRequest(
                "web push `content_type` must be a valid non-empty ASCII header value".to_owned(),
            ));
        }
        Ok(trimmed)
    }
}

pub(super) fn validate_endpoint(
    endpoint: &str,
    allow_insecure_http: bool,
) -> Result<Url, WebPushError> {
    let parsed = Url::parse(endpoint).map_err(|_| {
        WebPushError::InvalidSubscription("subscription endpoint is not a valid URL".to_owned())
    })?;
    let scheme_ok =
        parsed.scheme() == "https" || (allow_insecure_http && parsed.scheme() == "http");
    if !scheme_ok {
        return Err(WebPushError::InvalidSubscription(
            "subscription endpoint must use https".to_owned(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(WebPushError::InvalidSubscription(
            "subscription endpoint must include a host".to_owned(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WebPushError::InvalidSubscription(
            "subscription endpoint must not embed credentials".to_owned(),
        ));
    }
    Ok(parsed)
}

fn decode_url_base64(value: &str, field: &str) -> Result<Vec<u8>, WebPushError> {
    decode_base64_url(value).map_err(|_| {
        WebPushError::InvalidSubscription(format!("subscription `{field}` is not valid base64url"))
    })
}
