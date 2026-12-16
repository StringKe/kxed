//! 标准 Web Push 推送通道：RFC 8292 ES256 VAPID 鉴权、RFC 8291 `aes128gcm` 内容加密、公网防 SSRF 校验与 404/410 订阅失效丢弃。

mod config;
mod crypto;
mod error;
mod message;
mod notification;
mod p256;
mod resolver;
#[cfg(test)]
mod tests;
mod vapid;

pub use config::{
    WebPushConfig, DEFAULT_VAPID_EXPIRATION, DEFAULT_WEBPUSH_TTL, MAX_VAPID_EXPIRATION,
};
pub use crypto::encrypt_web_push_payload;
pub use error::WebPushError;
pub use message::{WebPushMessage, WebPushSubscription, WebPushUrgency, MAX_WEBPUSH_PAYLOAD_BYTES};
pub use notification::{
    DeclarativeWebPushNotification, WebPushNotification, WebPushNotificationAction,
    DECLARATIVE_WEBPUSH_CONTENT_TYPE, DECLARATIVE_WEBPUSH_VERSION, DEFAULT_WEBPUSH_CONTENT_TYPE,
};
pub use resolver::{WebPushCredentialFuture, WebPushCredentialResolver};
pub use vapid::sign_vapid_jwt;

use crate::http_client::{AppCtxHttp, HttpClientCapability, HttpClientError, HttpResponse};
use crate::notify::{ChannelDelivery, ChannelOutcome, NotifyChannel};
use kxed_core::plugin::PluginDeclaration;
use kxed_core::AppCtx;
use reqwest::StatusCode;
use resolver::{ResolvedWebPushCredentials, WebPushCredentialPool};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type InvalidSubscriptionHandler =
    dyn Fn(AppCtx, WebPushSubscription) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync;
type InvalidSubscriptionWithDeliveryHandler = dyn Fn(AppCtx, WebPushSubscription, ChannelDelivery) -> Pin<Box<dyn Future<Output = ()> + Send>>
    + Send
    + Sync;

/// 基于 `HttpClientPlugin` 与 `ring` 实现的标准 Web Push 通知通道。
/// 投递强制经 `only_public_targets()` 防 SSRF；上游 404/410 触发失效回调并按 `Dropped` 正常移除，429/503 携带 `Retry-After` 时按要求延时重试。
#[derive(Clone)]
pub struct WebPushChannel {
    credentials: Arc<WebPushCredentialPool>,
    on_invalid_subscription: Option<Arc<InvalidSubscriptionHandler>>,
    on_invalid_subscription_with_delivery: Option<Arc<InvalidSubscriptionWithDeliveryHandler>>,
}

impl fmt::Debug for WebPushChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("WebPushChannel");
        if let Some(default) = self.credentials.default_credentials() {
            s.field("subject", &default.subject)
                .field("default_ttl", &default.default_ttl)
                .field("public_key", &default.public_key_b64);
        }
        s.field("has_resolver", &self.credentials.has_resolver())
            .finish_non_exhaustive()
    }
}

impl WebPushChannel {
    /// 校验配置并预解析 P-256 VAPID 密钥对；配置有误时在装配期即失败，不拖到运行时投递。
    pub fn new(config: WebPushConfig) -> Result<Self, WebPushError> {
        let resolved = ResolvedWebPushCredentials::from_config(config)?;
        Ok(Self {
            credentials: Arc::new(WebPushCredentialPool::from_static(resolved)),
            on_invalid_subscription: None,
            on_invalid_subscription_with_delivery: None,
        })
    }

    /// 构造纯动态凭据模式的 Web Push 通道：每次投递经解析器按 `credential_key` 加载并缓存 VAPID 密钥。
    pub fn from_resolver<R>(resolver: R) -> Self
    where
        R: WebPushCredentialResolver,
    {
        Self {
            credentials: Arc::new(WebPushCredentialPool::from_resolver(Arc::new(resolver))),
            on_invalid_subscription: None,
            on_invalid_subscription_with_delivery: None,
        }
    }

    /// 在保留静态默认凭据的同时挂载动态凭据解析器；消息携带 `credential_key` 时走解析器，省略时沿用默认凭据。
    #[must_use]
    pub fn with_credential_resolver<R>(mut self, resolver: R) -> Self
    where
        R: WebPushCredentialResolver,
    {
        self.credentials = Arc::new(self.credentials.with_resolver(Arc::new(resolver)));
        self
    }

    /// 失效指定 `credential_key` 的本地 VAPID 凭据缓存。
    pub fn invalidate_credential(&self, credential_key: &str) {
        self.credentials.invalidate(credential_key);
    }

    /// 清空全部动态 VAPID 凭据缓存。
    pub fn clear_credential_cache(&self) {
        self.credentials.clear_cache();
    }

    /// 返回 65 字节未压缩 VAPID 公钥的无填充 Base64URL 编码，供浏览器前端注册 `PushManager.subscribe` 使用。
    /// 纯动态模式无静态默认凭据时返回空字符串，可改用 [`Self::default_vapid_public_key`]。
    pub fn vapid_public_key(&self) -> &str {
        self.default_vapid_public_key().unwrap_or("")
    }

    /// 返回静态默认凭据的 Base64URL VAPID 公钥；纯动态模式返回 `None`。
    pub fn default_vapid_public_key(&self) -> Option<&str> {
        self.credentials
            .default_credentials()
            .map(|cred| cred.public_key_b64.as_str())
    }

    /// 注册订阅失效回调：当推送服务返回 `404 Not Found` 或 `410 Gone` 时调用，以便业务删除已退订或过期的终端记录。
    #[must_use]
    pub fn on_invalid_subscription<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(AppCtx, WebPushSubscription) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_invalid_subscription = Some(Arc::new(move |ctx, sub| Box::pin(callback(ctx, sub))));
        self
    }

    /// 注册带投递上下文的订阅失效回调：经 Outbox 投递遇到 `404`/`410` 时可拿到 `recipient` 与 `notification_id`。
    #[must_use]
    pub fn on_invalid_subscription_with_delivery<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(AppCtx, WebPushSubscription, ChannelDelivery) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_invalid_subscription_with_delivery = Some(Arc::new(move |ctx, sub, delivery| {
            Box::pin(callback(ctx, sub, delivery))
        }));
        self
    }

    /// 同步发送单条 Web Push 消息，绕过 Outbox 直接返回投递结果。
    pub async fn send(
        &self,
        ctx: &AppCtx,
        message: WebPushMessage,
    ) -> Result<ChannelOutcome, WebPushError> {
        self.send_message(ctx, message, None).await
    }

    async fn notify_invalid(
        &self,
        ctx: &AppCtx,
        subscription: WebPushSubscription,
        delivery: Option<&ChannelDelivery>,
    ) {
        if let (Some(handler), Some(delivery)) =
            (&self.on_invalid_subscription_with_delivery, delivery)
        {
            handler(ctx.clone(), subscription.clone(), delivery.clone()).await;
        }
        if let Some(handler) = &self.on_invalid_subscription {
            handler(ctx.clone(), subscription).await;
        }
    }

    async fn send_message(
        &self,
        ctx: &AppCtx,
        message: WebPushMessage,
        delivery: Option<&ChannelDelivery>,
    ) -> Result<ChannelOutcome, WebPushError> {
        let creds = self
            .credentials
            .resolve(ctx, message.credential_key.as_deref())
            .await?;
        let validated = message
            .subscription
            .validate(creds.allow_insecure_http)?;
        let topic = message.validate_topic()?;
        let content_type = message.resolve_content_type()?;
        let plaintext = message.resolve_payload()?;
        let encrypted = match plaintext {
            Some(bytes) => Some(encrypt_web_push_payload(
                &validated.p256dh,
                &validated.auth,
                &bytes,
            )?),
            None => None,
        };
        let jwt = vapid::sign_with_key(
            &creds.key_pair,
            &creds.subject,
            creds.vapid_expiration,
            &validated.endpoint,
            vapid::current_unix_secs(),
        )?;
        let authorization = vapid::authorization_header(&jwt, &creds.public_key_b64);
        let ttl = message.ttl.unwrap_or(creds.default_ttl).to_string();

        // 推送 endpoint 由浏览器客户端上报，必须经过 only_public_targets() 阻断内网与元数据 SSRF。
        let client = ctx
            .http()
            .map_err(|_| {
                WebPushError::InvalidRequest("HttpClientPlugin is not registered".to_owned())
            })?
            .only_public_targets();
        let mut request = client
            .post(validated.endpoint.as_str())
            .header("authorization", &authorization)
            .header("ttl", &ttl);
        if let Some(topic) = topic {
            request = request.header("topic", topic);
        }
        if let Some(urgency) = message.urgency {
            request = request.header("urgency", urgency.as_header_value());
        }
        if let Some(ciphertext) = encrypted {
            request = request
                .header("content-encoding", "aes128gcm")
                .header("content-type", content_type)
                .body(ciphertext);
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(HttpClientError::TooLarge { .. }) => return Ok(ChannelOutcome::Delivered),
            Err(error) => return Err(map_http_error(error)),
        };
        self.settle_response(ctx, message.subscription, delivery, response)
            .await
    }

    async fn settle_response(
        &self,
        ctx: &AppCtx,
        subscription: WebPushSubscription,
        delivery: Option<&ChannelDelivery>,
        response: HttpResponse,
    ) -> Result<ChannelOutcome, WebPushError> {
        let status = response.status();
        if status.is_success() {
            return Ok(ChannelOutcome::Delivered);
        }
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE) {
            self.notify_invalid(ctx, subscription, delivery).await;
            return Ok(ChannelOutcome::dropped(format!(
                "web push subscription expired or gone ({status})"
            )));
        }
        if matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        ) {
            if let Some(delay) = response.retry_after() {
                return Ok(ChannelOutcome::retry_after(
                    delay,
                    format!("web push endpoint requested retry after ({status})"),
                ));
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                return Err(WebPushError::RateLimited {
                    reason: format!("web push endpoint returned {status}"),
                });
            }
            return Err(WebPushError::Unavailable {
                reason: format!("web push endpoint returned {status}"),
            });
        }
        if status == StatusCode::REQUEST_TIMEOUT || status.is_server_error() {
            return Err(WebPushError::Unavailable {
                reason: format!("web push endpoint returned {status}"),
            });
        }
        Err(WebPushError::Rejected {
            status: status.as_u16(),
            reason: truncate_body(&response.text()),
        })
    }
}

impl NotifyChannel for WebPushChannel {
    type Error = WebPushError;

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<HttpClientCapability>();
    }

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), WebPushError> {
        self.deliver_outcome(ctx, delivery).await.map(|_| ())
    }

    async fn deliver_outcome(
        &self,
        ctx: &AppCtx,
        delivery: &ChannelDelivery,
    ) -> Result<ChannelOutcome, WebPushError> {
        let message: WebPushMessage =
            serde_json::from_value(delivery.body.clone()).map_err(|error| {
                WebPushError::InvalidRequest(format!("invalid web push channel payload: {error}"))
            })?;
        self.send_message(ctx, message, Some(delivery)).await
    }
}

fn map_http_error(error: HttpClientError) -> WebPushError {
    match error {
        HttpClientError::PrivateTarget { .. } | HttpClientError::PrivateUpstream { .. } => {
            WebPushError::InvalidSubscription(
                "subscription endpoint resolves to a non-public address".to_owned(),
            )
        }
        HttpClientError::Timeout { .. } => WebPushError::Timeout {
            reason: error.to_string(),
        },
        HttpClientError::Connect { .. }
        | HttpClientError::DeadlineExceeded { .. }
        | HttpClientError::Busy { .. }
        | HttpClientError::Transfer { .. } => WebPushError::Unavailable {
            reason: error.to_string(),
        },
        other => WebPushError::InvalidRequest(other.to_string()),
    }
}

fn truncate_body(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "empty response body".to_owned();
    }
    kxed_utils::text::truncate_bytes(trimmed, 200).to_owned()
}
