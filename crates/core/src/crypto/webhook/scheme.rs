use crate::crypto::signer::SignatureError;
use crate::http::{HeaderMap, HeaderValue};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::fmt;

const KXED_SIGNATURE: &str = "kxed-signature";
const KXED_TIMESTAMP: &str = "kxed-timestamp";
const GITHUB_SIGNATURE: &str = "x-hub-signature-256";
const STRIPE_SIGNATURE: &str = "stripe-signature";
const STANDARD_HEADERS: [&str; 3] = ["webhook-id", "webhook-timestamp", "webhook-signature"];
/// Svix 托管的发送方（如 Clerk）用 `svix-` 前缀发同一格式。
const SVIX_HEADERS: [&str; 3] = ["svix-id", "svix-timestamp", "svix-signature"];
const HEX_PREFIX: &str = "sha256=";
const STANDARD_SECRET_PREFIX: &str = "whsec_";

/// 签名格式，由 [`super::WebhookSource::SCHEME`] 声明。`kxed` 是缺省，其余三种按提供方公开文档实现。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WebhookScheme {
    /// `Kxed-Signature: sha256=<hex>` 与 `Kxed-Timestamp`，MAC 输入是 `{timestamp}.{body}`。
    #[default]
    Kxed,
    /// `Stripe-Signature: t=<ts>,v1=<hex>`，MAC 输入是 `{t}.{body}`，密钥是 `whsec_` 开头的原文。
    Stripe,
    /// `X-Hub-Signature-256: sha256=<hex>`，MAC 输入只有 body，没有时间戳。
    Github,
    /// `webhook-id`、`webhook-timestamp` 与 `webhook-signature: v1,<base64>`，MAC 输入是 `{id}.{timestamp}.{body}`，密钥是 `whsec_` 加 base64。
    StandardWebhooks,
    /// `header` 里的原文与密钥原文按常量时间比较。不签 body、没有时间戳，host 只证明调用方知道 token；
    /// 重放与中间人改写都挡不住，去重由应用按业务 id 做。
    SharedToken { header: &'static str },
}

impl WebhookScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kxed => "kxed",
            Self::Stripe => "stripe",
            Self::Github => "github",
            Self::StandardWebhooks => "standard_webhooks",
            Self::SharedToken { .. } => "shared_token",
        }
    }

    /// 共享 token 格式要读的头；其余格式返回 `None`，它们走 body 签名。
    pub(super) fn shared_header(self) -> Option<&'static str> {
        match self {
            Self::SharedToken { header } => Some(header),
            _ => None,
        }
    }

    /// 验签要读的头，按 MAC 输入里出现的顺序。
    #[cfg(feature = "fuzz")]
    pub(in crate::crypto) fn headers(self) -> Vec<&'static str> {
        match self {
            Self::Kxed => vec![KXED_TIMESTAMP, KXED_SIGNATURE],
            Self::Stripe => vec![STRIPE_SIGNATURE],
            Self::Github => vec![GITHUB_SIGNATURE],
            Self::StandardWebhooks => STANDARD_HEADERS.to_vec(),
            Self::SharedToken { header } => vec![header],
        }
    }

    /// 配置里的密钥原文转成 HMAC 密钥；空密钥与解不开的 Standard Webhooks 密钥返回 `None`。
    /// 共享 token 格式不用 HMAC，原文就是要比对的 token。
    pub(super) fn key(self, secret: &str) -> Option<Box<[u8]>> {
        let key: Box<[u8]> = match self {
            Self::StandardWebhooks => {
                let encoded = secret
                    .strip_prefix(STANDARD_SECRET_PREFIX)
                    .unwrap_or(secret);
                STANDARD.decode(encoded).ok()?.into()
            }
            _ => secret.as_bytes().into(),
        };
        (!key.is_empty()).then_some(key)
    }

    pub(super) fn parse(self, headers: &HeaderMap) -> Result<Signed<'_>, SignatureError> {
        match self {
            Self::Kxed => {
                let timestamp = single(headers, KXED_TIMESTAMP)?;
                Ok(Signed {
                    prefix: format!("{timestamp}."),
                    timestamp: Some(timestamp),
                    id: None,
                    tags: vec![prefixed_hex(single(headers, KXED_SIGNATURE)?)?],
                })
            }
            Self::Github => Ok(Signed {
                prefix: String::new(),
                timestamp: None,
                id: None,
                tags: vec![prefixed_hex(single(headers, GITHUB_SIGNATURE)?)?],
            }),
            Self::Stripe => stripe(single(headers, STRIPE_SIGNATURE)?),
            Self::StandardWebhooks => standard(headers),
            Self::SharedToken { .. } => Err(SignatureError::Invalid),
        }
    }

    pub(super) fn signed_prefix(self, timestamp: &str, id: &str) -> String {
        match self {
            Self::Kxed | Self::Stripe => format!("{timestamp}."),
            Self::Github | Self::SharedToken { .. } => String::new(),
            Self::StandardWebhooks => format!("{id}.{timestamp}."),
        }
    }

    pub(super) fn signed_headers(self, timestamp: &str, id: &str, tag: &[u8]) -> HeaderMap {
        let hex = const_hex::encode(tag);
        let values: Vec<(&'static str, String)> = match self {
            Self::Kxed => vec![
                (KXED_SIGNATURE, format!("{HEX_PREFIX}{hex}")),
                (KXED_TIMESTAMP, timestamp.to_owned()),
            ],
            Self::Stripe => vec![(STRIPE_SIGNATURE, format!("t={timestamp},v1={hex}"))],
            Self::Github => vec![(GITHUB_SIGNATURE, format!("{HEX_PREFIX}{hex}"))],
            Self::StandardWebhooks => vec![
                (STANDARD_HEADERS[0], id.to_owned()),
                (STANDARD_HEADERS[1], timestamp.to_owned()),
                (STANDARD_HEADERS[2], format!("v1,{}", STANDARD.encode(tag))),
            ],
            // 共享 token 由 `Webhook::sign_at` 直接写原文，不经过 tag。
            Self::SharedToken { .. } => Vec::new(),
        };
        let mut headers = HeaderMap::with_capacity(values.len());
        for (name, value) in values {
            let value = HeaderValue::try_from(value).expect("signature headers are visible ASCII");
            headers.insert(name, value);
        }
        headers
    }
}

impl fmt::Display for WebhookScheme {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// 从头里解出的 MAC 输入前缀（body 之前的部分）、时间戳原文、已签的消息 id 与候选签名；任一候选对上即通过。
pub(super) struct Signed<'h> {
    pub(super) prefix: String,
    pub(super) timestamp: Option<&'h str>,
    pub(super) id: Option<&'h str>,
    pub(super) tags: Vec<[u8; 32]>,
}

fn prefixed_hex(value: &str) -> Result<[u8; 32], SignatureError> {
    value
        .strip_prefix(HEX_PREFIX)
        .and_then(|hex| const_hex::decode_to_array::<_, 32>(hex).ok())
        .ok_or(SignatureError::Invalid)
}

/// `t` 必须恰好一个；`v1` 可以有多个（对方轮换密钥的过渡期），解不开的 `v1` 与 `v0` 等其他项跳过。
fn stripe(value: &str) -> Result<Signed<'_>, SignatureError> {
    let mut timestamp = None;
    let mut tags = Vec::new();
    for (key, item) in value.split(',').filter_map(|item| item.split_once('=')) {
        match key {
            "t" if timestamp.is_none() => timestamp = Some(item),
            "t" => return Err(SignatureError::Invalid),
            "v1" => tags.extend(const_hex::decode_to_array::<_, 32>(item).ok()),
            _ => {}
        }
    }
    let timestamp = timestamp.ok_or(SignatureError::Invalid)?;
    non_empty(Signed {
        prefix: format!("{timestamp}."),
        timestamp: Some(timestamp),
        id: None,
        tags,
    })
}

/// 签名头是空格分隔的 `v1,<base64>` 列表，`v1a` 等其他版本跳过；`webhook-` 头缺失时读 `svix-` 头。
fn standard(headers: &HeaderMap) -> Result<Signed<'_>, SignatureError> {
    let [id, timestamp, signature] = if headers.contains_key(STANDARD_HEADERS[2]) {
        STANDARD_HEADERS
    } else {
        SVIX_HEADERS
    };
    let id = single(headers, id)?;
    let timestamp = single(headers, timestamp)?;
    let tags: Vec<[u8; 32]> = single(headers, signature)?
        .split(' ')
        .filter_map(|item| item.strip_prefix("v1,"))
        .filter_map(|encoded| STANDARD.decode(encoded).ok()?.try_into().ok())
        .collect();
    non_empty(Signed {
        prefix: format!("{id}.{timestamp}."),
        timestamp: Some(timestamp),
        id: Some(id),
        tags,
    })
}

fn non_empty(signed: Signed<'_>) -> Result<Signed<'_>, SignatureError> {
    if signed.tags.is_empty() {
        return Err(SignatureError::Invalid);
    }
    Ok(signed)
}

/// 同名头出现多次时拒绝，不猜哪一个是发送方写的。
pub(super) fn single<'h>(headers: &'h HeaderMap, name: &str) -> Result<&'h str, SignatureError> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().map_err(|_| SignatureError::Invalid),
        _ => Err(SignatureError::Invalid),
    }
}
