mod multipart;
mod pool;
mod redirect;
#[cfg(test)]
mod redirect_tests;
mod request;
mod response;
mod target_label;
mod targets;

pub use kxed_runtime::http_client::ProtocolRetryPolicy;
pub use multipart::{MultipartForm, MultipartPart};
pub use redirect::RedirectPolicy;
pub use request::HttpRequest;
pub use response::{parse_retry_after, HttpResponse, MAX_RESPONSE_BYTES};

use crate::http_client::{HttpClientConfig, HttpClientError};
use kxed_core::plugin::PluginResult;
use kxed_core::{AppCtx, RequestContext};
use pool::{build_default_pair, ClientPoolCache, ClientPoolKey};
use reqwest::Method;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// 出站 HTTP 客户端。clone 只复制句柄，全部句柄共用一个连接池。从 `ctx.http()` 取得的句柄绑定当前上下文：发出时带上 `x-request-id`，每次尝试的期限不超过 `AppCtx::deadline()` 的剩余时间。
#[derive(Clone)]
pub struct HttpClient {
    shared: Arc<Shared>,
    scope: Option<RequestContext>,
    deadline: Option<Instant>,
    filter: TargetFilter,
}

/// 地址过滤由谁打开：调用方显式要求时被拒是提交的 URL 不可用，只由配置打开时多半是配置的上游解析到了内网。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetFilter {
    Any,
    Configured,
    Requested,
}

struct Shared {
    client: reqwest::Client,
    public_client: reqwest::Client,
    variants: ClientPoolCache,
    #[cfg(feature = "testing")]
    user_agent: String,
    timeout: Duration,
    connect_timeout: Duration,
    in_flight: Arc<Semaphore>,
    response_bytes: Arc<Semaphore>,
    #[cfg(feature = "testing")]
    fake: Option<crate::http_client::HttpFake>,
}

pub(super) struct ExecutionOptions {
    response: response::BodyPolicy,
    pub redirect: RedirectPolicy,
    pub proxy_url: Option<String>,
    pub no_proxy: bool,
    pub protocol_retry: ProtocolRetryPolicy,
    pub connect_timeout: Option<Duration>,
}

impl HttpClient {
    /// 按 `settings` 建连接池；`HttpClientPlugin::new()` 在 start 时用 `http_client.*` 调用它，失败让 start 失败。
    pub fn new(settings: &HttpClientConfig) -> PluginResult<Self> {
        let (client, public_client) = build_default_pair(
            settings.connect_timeout,
            settings.user_agent.as_str(),
            #[cfg(feature = "testing")]
            false,
        )?;
        Ok(Self {
            shared: Arc::new(Shared {
                client,
                public_client,
                variants: ClientPoolCache::new(settings.user_agent.clone()),
                #[cfg(feature = "testing")]
                user_agent: settings.user_agent.clone(),
                timeout: settings.timeout,
                connect_timeout: settings.connect_timeout,
                in_flight: Arc::new(Semaphore::new(settings.max_in_flight.max(1))),
                response_bytes: Arc::new(Semaphore::new(
                    settings
                        .max_in_flight_response_bytes
                        .max(MAX_RESPONSE_BYTES),
                )),
                #[cfg(feature = "testing")]
                fake: None,
            }),
            scope: None,
            deadline: None,
            filter: if settings.only_public_targets {
                TargetFilter::Configured
            } else {
                TargetFilter::Any
            },
        })
    }

    /// 仅测试用：将默认池与变体池切换为明文 HTTP/2 prior knowledge，便于本地验证协议级重试行为。
    #[cfg(feature = "testing")]
    #[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
    pub fn with_http2_prior_knowledge(self) -> PluginResult<Self> {
        let (client, public_client) = build_default_pair(
            self.shared.connect_timeout,
            self.shared.user_agent.as_str(),
            true,
        )?;
        Ok(Self {
            shared: Arc::new(Shared {
                client,
                public_client,
                variants: ClientPoolCache::new_http2_prior_knowledge(
                    self.shared.user_agent.clone(),
                ),
                user_agent: self.shared.user_agent.clone(),
                timeout: self.shared.timeout,
                connect_timeout: self.shared.connect_timeout,
                in_flight: self.shared.in_flight.clone(),
                response_bytes: self.shared.response_bytes.clone(),
                fake: self.shared.fake.clone(),
            }),
            scope: self.scope,
            deadline: self.deadline,
            filter: self.filter,
        })
    }

    /// 缺省配置、请求先交给 `fake` 的客户端，供直接接收 `HttpClient` 的 service 在单元测试里使用。
    #[cfg(feature = "testing")]
    #[track_caller]
    pub fn fake(fake: &crate::http_client::HttpFake) -> Self {
        match Self::new(&HttpClientConfig::default()) {
            Ok(client) => client.with_fake(fake.clone()),
            Err(error) => panic!("{error}"),
        }
    }

    /// 同一个连接池，请求先交给 `fake`；没有路由匹配时按 `fake` 的 `allow_stray` 决定是否发出。
    #[cfg(feature = "testing")]
    pub(crate) fn with_fake(self, fake: crate::http_client::HttpFake) -> Self {
        Self {
            shared: Arc::new(Shared {
                client: self.shared.client.clone(),
                public_client: self.shared.public_client.clone(),
                variants: ClientPoolCache::new(self.shared.user_agent.clone()),
                user_agent: self.shared.user_agent.clone(),
                timeout: self.shared.timeout,
                connect_timeout: self.shared.connect_timeout,
                in_flight: self.shared.in_flight.clone(),
                response_bytes: self.shared.response_bytes.clone(),
                fake: Some(fake),
            }),
            scope: self.scope,
            deadline: self.deadline,
            filter: self.filter,
        }
    }

    /// 同一个连接池，绑定 `ctx` 的请求与截止时刻；没有截止时刻的上下文（Cron、lifecycle、未设期限的 Task）按配置期限发出。
    pub(crate) fn scoped(&self, ctx: &AppCtx) -> Self {
        Self {
            shared: self.shared.clone(),
            scope: ctx.request_context().cloned(),
            deadline: ctx.deadline(),
            filter: self.filter,
        }
    }

    /// 之后的请求只发往公网地址：目标是回环、私网、链路本地、ULA、CGNAT、云元数据等不可全局路由的地址时返回
    /// [`HttpClientError::PrivateTarget`]（422），请求不发出。URL 来自用户输入（webhook 回调、链接预览）时使用。
    pub fn only_public_targets(&self) -> Self {
        Self {
            filter: TargetFilter::Requested,
            ..self.clone()
        }
    }

    fn not_public(&self, target: &str) -> HttpClientError {
        let target = target.to_owned();
        match self.filter {
            TargetFilter::Requested => HttpClientError::PrivateTarget { target },
            _ => HttpClientError::PrivateUpstream { target },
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

    /// URL 写错不在这里报错，`send` 时返回 [`HttpClientError::InvalidRequest`]，调用链保持一条 `?`。
    pub fn request(&self, method: Method, url: &str) -> HttpRequest {
        let builder = self.shared.client.request(method.clone(), url);
        HttpRequest::new(self.clone(), method, builder)
    }

    /// 本次尝试可用的时长：调用方给的或配置的期限，再受请求剩余时间约束；剩余为零时返回 `None`。
    fn attempt_timeout(&self, requested: Option<Duration>) -> Option<Duration> {
        let limit = requested.unwrap_or(self.shared.timeout);
        let Some(deadline) = self.deadline else {
            return Some(limit);
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        (!remaining.is_zero()).then(|| limit.min(remaining))
    }

    /// 等完 `pause` 之后请求仍有剩余时间。
    fn has_time_for(&self, pause: Duration) -> bool {
        self.deadline.is_none_or(|deadline| {
            Instant::now()
                .checked_add(pause)
                .is_some_and(|end| end < deadline)
        })
    }

    fn request_id(&self) -> Option<&str> {
        self.scope.as_ref().map(RequestContext::request_id)
    }

    async fn execute(
        &self,
        mut request: reqwest::Request,
        timeout: Duration,
        target: &str,
        options: &ExecutionOptions,
    ) -> Result<HttpResponse, HttpClientError> {
        #[cfg(feature = "testing")]
        if let Some(answer) = self
            .shared
            .fake
            .as_ref()
            .and_then(|fake| fake.answer(&request, target))
        {
            return answer.and_then(|reply| reply.limit_fake(options.response));
        }
        let public_only = self.filter != TargetFilter::Any;
        if public_only && !targets::literal_is_public(request.url()) {
            return Err(self.not_public(target));
        }
        let client = self.select_client(public_only, options, target)?;
        // 等名额的时间算在这次尝试的期限里，回包读完才归还名额。
        let started = Instant::now();
        let permit = tokio::time::timeout(timeout, self.shared.in_flight.clone().acquire_owned())
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| HttpClientError::Busy {
                target: target.to_owned(),
            })?;
        let remaining = timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(HttpClientError::Busy {
                target: target.to_owned(),
            });
        }
        *request.timeout_mut() = Some(remaining);
        let response = client.execute(request).await.map_err(|error| {
            if targets::rejected(&error) {
                self.not_public(target)
            } else {
                sent_failure(target, &error)
            }
        })?;
        let deadline = started + timeout;
        let budget = &self.shared.response_bytes;
        let response =
            HttpResponse::read(response, target, budget, deadline, options.response).await;
        drop(permit);
        response
    }

    fn select_client(
        &self,
        public_only: bool,
        options: &ExecutionOptions,
        target: &str,
    ) -> Result<reqwest::Client, HttpClientError> {
        let is_default = options.redirect == RedirectPolicy::SameOrigin
            && options.proxy_url.is_none()
            && !options.no_proxy
            && options.protocol_retry == ProtocolRetryPolicy::Default
            && options
                .connect_timeout
                .is_none_or(|t| t == self.shared.connect_timeout);
        if is_default {
            return Ok(if public_only {
                self.shared.public_client.clone()
            } else {
                self.shared.client.clone()
            });
        }
        let key = ClientPoolKey {
            proxy_url: options.proxy_url.clone(),
            no_proxy: options.no_proxy,
            connect_timeout: options
                .connect_timeout
                .unwrap_or(self.shared.connect_timeout),
            redirect: options.redirect,
            protocol_retry: options.protocol_retry,
            public_only,
        };
        self.shared.variants.get_or_build(key, target)
    }
}

/// 建连阶段（含 DNS、TLS）失败时请求确定没有发出；之后的失败都可能已被对方执行。
fn sent_failure(target: &str, error: &reqwest::Error) -> HttpClientError {
    let target = target.to_owned();
    if error.is_connect() {
        HttpClientError::Connect { target }
    } else if error.is_timeout() {
        HttpClientError::Timeout { target }
    } else {
        HttpClientError::Transfer { target }
    }
}

impl std::fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpClient")
            .field("timeout", &self.shared.timeout)
            .field("request_scoped", &self.scope.is_some())
            .field("deadline", &self.deadline)
            .field("target_filter", &self.filter)
            .finish_non_exhaustive()
    }
}
