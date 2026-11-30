//! FCM HTTP v1 推送通道：Google Service Account RS256 OAuth2 单飞令牌缓存、401 强制重刷重试一次与 `UNREGISTERED` 失效令牌丢弃。

mod config;
mod error;
mod message;
mod oauth;
#[cfg(test)]
mod tests;

pub use config::{FcmConfig, DEFAULT_FCM_ENDPOINT_BASE, DEFAULT_FCM_TOKEN_URI};
pub use error::FcmError;
pub use message::FcmMessage;

use crate::http_client::{
    AppCtxHttp, HttpClient, HttpClientCapability, HttpClientError, HttpResponse,
};
use crate::notify::{ChannelDelivery, ChannelOutcome, NotifyChannel};
use error::parse_google_rpc_error;
use kxed_core::plugin::PluginDeclaration;
use kxed_core::{AppCtx, ExposeSecret, SecretString};
use oauth::{FcmTokenCache, TokenOutcome};
use reqwest::StatusCode;
use serde_json::Value;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type InvalidTokenHandler =
    dyn Fn(AppCtx, String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync;

struct FcmInner {
    project_id: String,
    send_url: String,
    tokens: FcmTokenCache,
}

/// 基于 `HttpClientPlugin`、`ring` 与 `jsonwebtoken` 实现的 FCM HTTP v1 通知通道。
/// 自动维护进程级 OAuth2 Access Token 单飞缓存；遇到 401 强制重刷并重试一次；遇到 `UNREGISTERED` 或 404 触发失效回调并按 `Dropped` 正常移除。
#[derive(Clone)]
pub struct FcmChannel {
    inner: Arc<FcmInner>,
    on_invalid_token: Option<Arc<InvalidTokenHandler>>,
}

impl fmt::Debug for FcmChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FcmChannel")
            .field("project_id", &self.inner.project_id)
            .field("send_url", &self.inner.send_url)
            .finish_non_exhaustive()
    }
}

impl FcmChannel {
    /// 校验配置并预解析 Service Account RSA 私钥；配置有误时在装配期即报错。
    pub fn new(config: FcmConfig) -> Result<Self, FcmError> {
        let key_pair = config.parse_key_pair()?;
        let send_url = config.send_url();
        let tokens = FcmTokenCache::new(config.client_email, config.token_uri, key_pair);
        Ok(Self {
            inner: Arc::new(FcmInner {
                project_id: config.project_id,
                send_url,
                tokens,
            }),
            on_invalid_token: None,
        })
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

    async fn notify_invalid_token(&self, ctx: &AppCtx, device_token: String) {
        if let Some(handler) = &self.on_invalid_token {
            handler(ctx.clone(), device_token).await;
        }
    }

    async fn send_message(
        &self,
        ctx: &AppCtx,
        message: FcmMessage,
    ) -> Result<ChannelOutcome, FcmError> {
        let wire_body = message.to_wire_body()?;
        let client = ctx.http().map_err(|_| {
            FcmError::InvalidRequest("HttpClientPlugin is not registered".to_owned())
        })?;
        let access_token = match self.inner.tokens.access_token(&client).await? {
            TokenOutcome::Token(token) => token,
            TokenOutcome::RetryAfter { delay, reason } => {
                return Ok(ChannelOutcome::retry_after(delay, reason));
            }
        };

        let first = match self.post_message(&client, &access_token, &wire_body).await {
            Ok(response) => response,
            Err(HttpClientError::TooLarge { .. }) => return Ok(ChannelOutcome::Delivered),
            Err(error) => return Err(map_fcm_http_error(error)),
        };
        if first.status() == StatusCode::UNAUTHORIZED {
            let refreshed = match self
                .inner
                .tokens
                .refresh_after_unauthorized(&client, &access_token)
                .await?
            {
                TokenOutcome::Token(token) => token,
                TokenOutcome::RetryAfter { delay, reason } => {
                    return Ok(ChannelOutcome::retry_after(delay, reason));
                }
            };
            let second = match self.post_message(&client, &refreshed, &wire_body).await {
                Ok(response) => response,
                Err(HttpClientError::TooLarge { .. }) => return Ok(ChannelOutcome::Delivered),
                Err(error) => return Err(map_fcm_http_error(error)),
            };
            return self.settle_response(ctx, message.token, second).await;
        }
        self.settle_response(ctx, message.token, first).await
    }

    async fn post_message(
        &self,
        client: &HttpClient,
        access_token: &SecretString,
        wire_body: &Value,
    ) -> Result<HttpResponse, HttpClientError> {
        client
            .post(&self.inner.send_url)
            .with_token(access_token.expose_secret())
            .json(wire_body)
            .send()
            .await
    }

    async fn settle_response(
        &self,
        ctx: &AppCtx,
        device_token: String,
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
            self.notify_invalid_token(ctx, device_token).await;
            return Ok(ChannelOutcome::dropped(format!(
                "fcm device token unregistered ({status}): {reason}"
            )));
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
        self.send_message(ctx, message).await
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
