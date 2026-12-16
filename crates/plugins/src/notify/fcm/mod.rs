//! FCM HTTP v1 推送通道：Google Service Account RS256 OAuth2 单飞令牌缓存、401 强制重刷重试一次与 `UNREGISTERED` 失效令牌丢弃。

mod config;
mod error;
mod message;
mod oauth;
mod resolver;
#[cfg(test)]
mod tests;
mod wire;

pub use config::{FcmConfig, DEFAULT_FCM_ENDPOINT_BASE, DEFAULT_FCM_TOKEN_URI};
pub use error::FcmError;
pub use message::{FcmMessage, FcmTarget};
pub use resolver::{FcmCredentialFuture, FcmCredentialResolver};

use crate::http_client::{
    AppCtxHttp, HttpClient, HttpClientCapability, HttpClientError, HttpResponse,
};
use crate::notify::{ChannelDelivery, ChannelOutcome, NotifyChannel};
use error::parse_google_rpc_error;
use kxed_core::plugin::PluginDeclaration;
use kxed_core::{AppCtx, ExposeSecret, SecretString};
use oauth::TokenOutcome;
use reqwest::StatusCode;
use resolver::{FcmCredentialPool, ResolvedFcmCredentials};
use serde_json::Value;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type InvalidTokenHandler =
    dyn Fn(AppCtx, String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync;
type InvalidTokenWithDeliveryHandler = dyn Fn(AppCtx, String, ChannelDelivery) -> Pin<Box<dyn Future<Output = ()> + Send>>
    + Send
    + Sync;

/// 基于 `HttpClientPlugin`、`ring` 与 `jsonwebtoken` 实现的 FCM HTTP v1 通知通道。
/// 自动维护进程级 OAuth2 Access Token 单飞缓存；遇到 401 强制重刷并重试一次；遇到 `UNREGISTERED` 或 404 触发失效回调并按 `Dropped` 正常移除。
#[derive(Clone)]
pub struct FcmChannel {
    credentials: Arc<FcmCredentialPool>,
    on_invalid_token: Option<Arc<InvalidTokenHandler>>,
    on_invalid_token_with_delivery: Option<Arc<InvalidTokenWithDeliveryHandler>>,
}

impl fmt::Debug for FcmChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("FcmChannel");
        if let Some(default) = self.credentials.default_credentials() {
            s.field("project_id", &default.project_id)
                .field("send_url", &default.send_url);
        }
        s.field("has_resolver", &self.credentials.has_resolver())
            .finish_non_exhaustive()
    }
}

impl FcmChannel {
    /// 校验配置并预解析 Service Account RSA 私钥；配置有误时在装配期即报错。
    pub fn new(config: FcmConfig) -> Result<Self, FcmError> {
        let resolved = ResolvedFcmCredentials::from_config(config)?;
        Ok(Self {
            credentials: Arc::new(FcmCredentialPool::from_static(resolved)),
            on_invalid_token: None,
            on_invalid_token_with_delivery: None,
        })
    }

    /// 构造纯动态凭据模式的 FCM 通道：按 `credential_key` 解析凭据并维护按 key 隔离的 OAuth2 令牌池。
    pub fn from_resolver<R>(resolver: R) -> Self
    where
        R: FcmCredentialResolver,
    {
        Self {
            credentials: Arc::new(FcmCredentialPool::from_resolver(Arc::new(resolver))),
            on_invalid_token: None,
            on_invalid_token_with_delivery: None,
        }
    }

    /// 在保留静态默认凭据的同时挂载动态凭据解析器；消息携带 `credential_key` 时走解析器，省略时沿用默认凭据。
    #[must_use]
    pub fn with_credential_resolver<R>(mut self, resolver: R) -> Self
    where
        R: FcmCredentialResolver,
    {
        self.credentials = Arc::new(self.credentials.with_resolver(Arc::new(resolver)));
        self
    }

    /// 失效指定 `credential_key` 的本地 FCM 凭据与令牌缓存。
    pub fn invalidate_credential(&self, credential_key: &str) {
        self.credentials.invalidate(credential_key);
    }

    /// 清空全部动态 FCM 凭据与令牌缓存。
    pub fn clear_credential_cache(&self) {
        self.credentials.clear_cache();
    }

    /// 注册设备令牌失效回调：当 FCM 返回 `UNREGISTERED` 或 `404 Not Found` 时调用，以便业务清理已卸载或失效的设备令牌。
    #[must_use]
    pub fn on_invalid_token<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(AppCtx, String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_invalid_token = Some(Arc::new(move |ctx, token| Box::pin(callback(ctx, token))));
        self
    }

    /// 注册带投递上下文的设备令牌失效回调：经 Outbox 投递遇到 `UNREGISTERED`/`404` 时可拿到 `recipient` 与 `notification_id`。
    #[must_use]
    pub fn on_invalid_token_with_delivery<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(AppCtx, String, ChannelDelivery) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_invalid_token_with_delivery = Some(Arc::new(move |ctx, token, delivery| {
            Box::pin(callback(ctx, token, delivery))
        }));
        self
    }

    /// 同步发送单条 FCM 消息，绕过 Outbox 直接返回投递结果。
    pub async fn send(
        &self,
        ctx: &AppCtx,
        message: FcmMessage,
    ) -> Result<ChannelOutcome, FcmError> {
        self.send_message(ctx, message, None).await
    }

    async fn notify_invalid_token(
        &self,
        ctx: &AppCtx,
        device_token: String,
        delivery: Option<&ChannelDelivery>,
    ) {
        if let (Some(handler), Some(delivery)) = (&self.on_invalid_token_with_delivery, delivery) {
            handler(ctx.clone(), device_token.clone(), delivery.clone()).await;
        }
        if let Some(handler) = &self.on_invalid_token {
            handler(ctx.clone(), device_token).await;
        }
    }

    async fn send_message(
        &self,
        ctx: &AppCtx,
        message: FcmMessage,
        delivery: Option<&ChannelDelivery>,
    ) -> Result<ChannelOutcome, FcmError> {
        let creds = self
            .credentials
            .resolve(ctx, message.credential_key.as_deref())
            .await?;
        let wire_body = message.to_wire_body()?;
        let device_token = match message.target {
            FcmTarget::Token(token) => Some(token),
            FcmTarget::Topic(_) | FcmTarget::Condition(_) => None,
        };
        let client = ctx.http().map_err(|_| {
            FcmError::InvalidRequest("HttpClientPlugin is not registered".to_owned())
        })?;
        let access_token = match creds.tokens.access_token(&client).await? {
            TokenOutcome::Token(token) => token,
            TokenOutcome::RetryAfter { delay, reason } => {
                return Ok(ChannelOutcome::retry_after(delay, reason));
            }
        };

        let first = match Self::post_message(&creds, &client, &access_token, &wire_body).await {
            Ok(response) => response,
            Err(HttpClientError::TooLarge { .. }) => return Ok(ChannelOutcome::Delivered),
            Err(error) => return Err(map_fcm_http_error(error)),
        };
        if first.status() == StatusCode::UNAUTHORIZED {
            let refreshed = match creds
                .tokens
                .refresh_after_unauthorized(&client, &access_token)
                .await?
            {
                TokenOutcome::Token(token) => token,
                TokenOutcome::RetryAfter { delay, reason } => {
                    return Ok(ChannelOutcome::retry_after(delay, reason));
                }
            };
            let second = match Self::post_message(&creds, &client, &refreshed, &wire_body).await {
                Ok(response) => response,
                Err(HttpClientError::TooLarge { .. }) => return Ok(ChannelOutcome::Delivered),
                Err(error) => return Err(map_fcm_http_error(error)),
            };
            return self
                .settle_response(ctx, device_token, delivery, second)
                .await;
        }
        self.settle_response(ctx, device_token, delivery, first)
            .await
    }

    async fn post_message(
        creds: &ResolvedFcmCredentials,
        client: &HttpClient,
        access_token: &SecretString,
        wire_body: &Value,
    ) -> Result<HttpResponse, HttpClientError> {
        client
            .post(&creds.send_url)
            .with_token(access_token.expose_secret())
            .json(wire_body)
            .send()
            .await
    }

    async fn settle_response(
        &self,
        ctx: &AppCtx,
        device_token: Option<String>,
        delivery: Option<&ChannelDelivery>,
        response: HttpResponse,
    ) -> Result<ChannelOutcome, FcmError> {
        let status = response.status();
        if status.is_success() {
            return Ok(ChannelOutcome::Delivered);
        }
        let rpc = parse_google_rpc_error(response.bytes());
        let error_code = rpc.fcm_error_code.as_deref();
        let reason = rpc
            .message
            .or(rpc.status)
            .unwrap_or_else(|| format!("fcm returned {status}"));

        if error_code == Some("UNREGISTERED") || status == StatusCode::NOT_FOUND {
            if let Some(token) = device_token {
                self.notify_invalid_token(ctx, token, delivery).await;
                return Ok(ChannelOutcome::dropped(format!(
                    "fcm device token unregistered ({status}): {reason}"
                )));
            }
            return Err(FcmError::Rejected {
                status: status.as_u16(),
                error_code: rpc.fcm_error_code,
                reason,
            });
        }
        if status == StatusCode::UNAUTHORIZED {
            return Err(FcmError::Denied { reason });
        }
        if error_code == Some("QUOTA_EXCEEDED")
            || matches!(
                status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
            )
        {
            if let Some(delay) = response.retry_after() {
                return Ok(ChannelOutcome::retry_after(
                    delay,
                    format!("fcm requested retry after ({status}): {reason}"),
                ));
            }
            if error_code == Some("QUOTA_EXCEEDED") || status == StatusCode::TOO_MANY_REQUESTS {
                return Err(FcmError::RateLimited { reason });
            }
            return Err(FcmError::Unavailable { reason });
        }
        if matches!(
            error_code,
            Some("INVALID_ARGUMENT" | "SENDER_ID_MISMATCH" | "THIRD_PARTY_AUTH_ERROR")
        ) {
            return Err(FcmError::Rejected {
                status: status.as_u16(),
                error_code: rpc.fcm_error_code,
                reason,
            });
        }
        if matches!(error_code, Some("INTERNAL" | "UNAVAILABLE"))
            || status == StatusCode::REQUEST_TIMEOUT
            || status.is_server_error()
        {
            return Err(FcmError::Unavailable { reason });
        }
        Err(FcmError::Rejected {
            status: status.as_u16(),
            error_code: rpc.fcm_error_code,
            reason,
        })
    }
}

impl NotifyChannel for FcmChannel {
    type Error = FcmError;

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<HttpClientCapability>();
    }

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), FcmError> {
        self.deliver_outcome(ctx, delivery).await.map(|_| ())
    }

    async fn deliver_outcome(
        &self,
        ctx: &AppCtx,
        delivery: &ChannelDelivery,
    ) -> Result<ChannelOutcome, FcmError> {
        let message: FcmMessage =
            serde_json::from_value(delivery.body.clone()).map_err(|error| {
                FcmError::InvalidRequest(format!("invalid fcm channel payload: {error}"))
            })?;
        self.send_message(ctx, message, Some(delivery)).await
    }
}

fn map_fcm_http_error(error: HttpClientError) -> FcmError {
    match error {
        HttpClientError::Timeout { .. } => FcmError::Timeout {
            reason: error.to_string(),
        },
        HttpClientError::Connect { .. }
        | HttpClientError::DeadlineExceeded { .. }
        | HttpClientError::Busy { .. }
        | HttpClientError::Transfer { .. } => FcmError::Unavailable {
            reason: error.to_string(),
        },
        other => FcmError::InvalidRequest(other.to_string()),
    }
}
