mod request;
mod response;

pub use request::HttpRequest;
pub use response::{HttpResponse, MAX_RESPONSE_BYTES};

use crate::{HttpClientSettings, OutboundErr};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{AppCtx, RequestContext};
use reqwest::Method;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 出站 HTTP 客户端。clone 只复制句柄，全部句柄共用一个连接池。从 `ctx.http()` 取得的句柄绑定当前上下文：
/// 发出时带上 `x-request-id`，每次尝试的期限不超过 `AppCtx::deadline()` 的剩余时间。
#[derive(Clone)]
pub struct HttpClient {
    shared: Arc<Shared>,
    scope: Option<RequestContext>,
    deadline: Option<Instant>,
}

struct Shared {
    client: reqwest::Client,
    timeout: Duration,
    #[cfg(feature = "testing")]
    fake: Option<crate::HttpFake>,
}

impl HttpClient {
    /// 按 `settings` 建连接池；`HttpClientPlugin::new()` 在 start 时用 `http_client.*` 调用它，失败让 start 失败。
    pub fn new(settings: &HttpClientSettings) -> PluginResult<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(settings.connect_timeout)
            .user_agent(settings.user_agent.as_str())
            .build()
            .map_err(|error| {
                PluginError::from(format!("http_client could not be built: {error}"))
            })?;
        Ok(Self {
            shared: Arc::new(Shared {
                client,
                timeout: settings.timeout,
                #[cfg(feature = "testing")]
                fake: None,
            }),
            scope: None,
            deadline: None,
        })
    }

    /// 缺省配置、请求先交给 `fake` 的客户端，供直接接收 `HttpClient` 的 service 在单元测试里使用。
    #[cfg(feature = "testing")]
    #[track_caller]
    pub fn fake(fake: &crate::HttpFake) -> Self {
        match Self::new(&HttpClientSettings::default()) {
            Ok(client) => client.with_fake(fake.clone()),
            Err(error) => panic!("{error}"),
        }
    }

    /// 同一个连接池，请求先交给 `fake`；没有路由匹配时按 `fake` 的 `allow_stray` 决定是否发出。
    #[cfg(feature = "testing")]
    pub(crate) fn with_fake(self, fake: crate::HttpFake) -> Self {
        Self {
            shared: Arc::new(Shared {
                client: self.shared.client.clone(),
                timeout: self.shared.timeout,
                fake: Some(fake),
            }),
            scope: self.scope,
            deadline: self.deadline,
        }
    }

    /// 同一个连接池，绑定 `ctx` 的请求与截止时刻；没有截止时刻的上下文（Cron、lifecycle、未设期限的 Task）按配置期限发出。
    pub(crate) fn scoped(&self, ctx: &AppCtx) -> Self {
        Self {
            shared: self.shared.clone(),
            scope: ctx.request_context().cloned(),
            deadline: ctx.deadline(),
        }
    }

    pub fn get(&self, url: &str) -> HttpRequest {
        self.request(Method::GET, url)
    }

    pub fn post(&self, url: &str) -> HttpRequest {
        self.request(Method::POST, url)
    }

    pub fn put(&self, url: &str) -> HttpRequest {
        self.request(Method::PUT, url)
    }

    pub fn patch(&self, url: &str) -> HttpRequest {
        self.request(Method::PATCH, url)
    }

    pub fn delete(&self, url: &str) -> HttpRequest {
        self.request(Method::DELETE, url)
    }

    pub fn head(&self, url: &str) -> HttpRequest {
        self.request(Method::HEAD, url)
    }

    /// URL 写错不在这里报错，`send` 时返回 [`OutboundErr::InvalidRequest`]，调用链保持一条 `?`。
    pub fn request(&self, method: Method, url: &str) -> HttpRequest {
        let builder = self.shared.client.request(method.clone(), url);
        HttpRequest::new(self.clone(), method, builder)
    }

    /// 本次尝试可用的时长：调用方给的或配置的期限，再受请求剩余时间约束；剩余为零时返回 `None`。
    fn attempt_timeout(&self, requested: Option<Duration>) -> Option<Duration> {
        let limit = requested.unwrap_or(self.shared.timeout);
        let Some(deadline) = self.deadline() else {
            return Some(limit);
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        (!remaining.is_zero()).then(|| limit.min(remaining))
    }

    /// 等完 `pause` 之后请求仍有剩余时间。
    fn has_time_for(&self, pause: Duration) -> bool {
        self.deadline().is_none_or(|deadline| {
            Instant::now()
                .checked_add(pause)
                .is_some_and(|end| end < deadline)
        })
    }

    fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    fn request_id(&self) -> Option<&str> {
        self.scope.as_ref().map(RequestContext::request_id)
    }

    async fn execute(
        &self,
        mut request: reqwest::Request,
        timeout: Duration,
        target: &str,
    ) -> Result<HttpResponse, OutboundErr> {
        #[cfg(feature = "testing")]
        if let Some(answer) = self
            .shared
            .fake
            .as_ref()
            .and_then(|fake| fake.answer(&request, target))
        {
            return answer;
        }
        *request.timeout_mut() = Some(timeout);
        let response = self
            .shared
            .client
            .execute(request)
            .await
            .map_err(|error| sent_failure(target, &error))?;
        HttpResponse::read(response, target).await
    }
}

/// 建连阶段（含 DNS、TLS）失败时请求确定没有发出；之后的失败都可能已被对方执行。
fn sent_failure(target: &str, error: &reqwest::Error) -> OutboundErr {
    let target = target.to_owned();
    if error.is_connect() {
        OutboundErr::Connect { target }
    } else if error.is_timeout() {
        OutboundErr::Timeout { target }
    } else {
        OutboundErr::Transfer { target }
    }
}

impl std::fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpClient")
            .field("timeout", &self.shared.timeout)
            .field("request_scoped", &self.scope.is_some())
            .field("deadline", &self.deadline)
            .finish_non_exhaustive()
    }
}
