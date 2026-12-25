use super::multipart::MultipartForm;
use super::redirect::RedirectPolicy;
use super::response::BodyPolicy;
use super::target_label::target_of;
use super::{ExecutionOptions, HttpClient, HttpResponse, ProtocolRetryPolicy};
use crate::http_client::HttpClientError;
use crate::http_client::error::status_class;
use crate::http_client::pacer::TargetCircuitBreaker;
use bytes::Bytes;
use kxed_core::CallFailure;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, RequestBuilder};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::Duration;

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");

/// 一次出站请求的写法：`ctx.http()?.post(url).json(&order).retry(3, backoff).receive_json::<Reply>().await?`。
#[must_use = "an outbound request does nothing until it is sent"]
pub struct HttpRequest {
    client: HttpClient,
    method: Method,
    builder: RequestBuilder,
    timeout: Option<Duration>,
    response: BodyPolicy,
    connect_timeout: Option<Duration>,
    redirect: RedirectPolicy,
    proxy_url: Option<String>,
    no_proxy: bool,
    protocol_retry: ProtocolRetryPolicy,
    build_error: Option<String>,
    circuit_breaker: Option<(Arc<TargetCircuitBreaker>, String)>,
    attempts: u32,
    backoff: Duration,
    idempotent: bool,
}

impl HttpRequest {
    pub(super) fn new(client: HttpClient, method: Method, builder: RequestBuilder) -> Self {
        let idempotent = matches!(
            method,
            Method::GET
                | Method::HEAD
                | Method::OPTIONS
                | Method::PUT
                | Method::DELETE
                | Method::TRACE
        );
        Self {
            client,
            method,
            builder,
            timeout: None,
            response: BodyPolicy::default(),
            connect_timeout: None,
            redirect: RedirectPolicy::SameOrigin,
            proxy_url: None,
            no_proxy: false,
            protocol_retry: ProtocolRetryPolicy::Default,
            build_error: None,
            circuit_breaker: None,
            attempts: 1,
            backoff: Duration::ZERO,
            idempotent,
        }
    }

    fn map(mut self, change: impl FnOnce(RequestBuilder) -> RequestBuilder) -> Self {
        self.builder = change(self.builder);
        self
    }

    /// 名字或值不合法时 `send` 返回 [`HttpClientError::InvalidRequest`]。
    pub fn header(self, name: &str, value: &str) -> Self {
        self.map(|builder| builder.header(name, value))
    }

    /// `Authorization: Bearer <token>`；测试请求 `TestRequest::with_token` 同名。
    pub fn with_token(self, token: impl std::fmt::Display) -> Self {
        self.map(|builder| builder.bearer_auth(token))
    }

    pub fn with_basic_auth(self, username: &str, password: &str) -> Self {
        self.map(|builder| builder.basic_auth(username, Some(password)))
    }

    pub fn query<T: Serialize + ?Sized>(self, query: &T) -> Self {
        self.map(|builder| builder.query(query))
    }

    /// JSON 请求体，`Content-Type: application/json`；测试请求 `TestRequest::json` 同名。
    pub fn json<T: Serialize + ?Sized>(self, body: &T) -> Self {
        self.map(|builder| builder.json(body))
    }

    /// 表单请求体，`Content-Type: application/x-www-form-urlencoded`。
    pub fn form<T: Serialize + ?Sized>(self, body: &T) -> Self {
        self.map(|builder| builder.form(body))
    }

    /// `multipart/form-data` 上传体；采用内存编码，支持 `HttpFake` 断言与安全重试。
    pub fn multipart(mut self, form: MultipartForm) -> Self {
        match form.encode() {
            Ok((content_type, body)) => {
                self.builder = self.builder.header(CONTENT_TYPE, content_type).body(body);
            }
            Err(reason) => {
                self.build_error = Some(reason);
            }
        }
        self
    }

    pub fn body(self, body: impl Into<Bytes>) -> Self {
        let body: Bytes = body.into();
        self.map(|builder| builder.body(body))
    }

    /// 覆写本次请求的重定向策略（默认 [`RedirectPolicy::SameOrigin`]）。
    pub fn redirect(mut self, policy: RedirectPolicy) -> Self {
        self.redirect = policy;
        self
    }

    /// 经指定 HTTP(S) 代理发出本次请求（按 `(proxy_url, connect_timeout, redirect)` 缓存连接池，非法地址 fail-closed 拒绝）。
    pub fn proxy(mut self, proxy_url: impl Into<String>) -> Self {
        self.proxy_url = Some(proxy_url.into());
        self
    }

    /// 显式忽略系统代理环境变量直连目标地址（与 `proxy` 同时启用时 fail-closed 拒绝）。
    pub fn no_proxy(mut self) -> Self {
        self.no_proxy = true;
        self
    }

    /// 覆写底层传输（`reqwest`）协议级重试策略；设为 [`ProtocolRetryPolicy::Never`] 时禁用 HTTP/2 `REFUSED_STREAM` 等协议自动重发，并按策略独立缓存连接池。
    pub fn protocol_retry(mut self, policy: ProtocolRetryPolicy) -> Self {
        self.protocol_retry = policy;
        self
    }

    /// 覆写本次请求的建连超时（与 `proxy` 组合时会独立缓存连接池）。
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = Some(timeout);
        self
    }

    /// 挂载目标级熔断器：打开态直接返回 [`HttpClientError::CircuitOpen`]，成功/失败自动回写状态机。
    pub fn with_circuit_breaker(
        mut self,
        breaker: Arc<TargetCircuitBreaker>,
        target_key: impl Into<String>,
    ) -> Self {
        self.circuit_breaker = Some((breaker, target_key.into()));
        self
    }

    /// 本次调用每次尝试的期限，替代 `http_client.timeout`；仍受请求剩余时间约束。
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// 限制本次请求保留的响应字节，最高为 [`super::MAX_RESPONSE_BYTES`]。
    /// 2xx 超限后在原期限内读完并丢弃，完整传输才报 `TooLarge`。其他状态保留不超过上限的前缀。
    pub fn max_response_bytes(mut self, limit: usize) -> Self {
        self.response.limit = Some(limit.min(super::MAX_RESPONSE_BYTES));
        self
    }

    /// 非 2xx 只取状态和响应头，不等待正文。
    pub fn skip_error_body(mut self) -> Self {
        self.response.skip_error_body = true;
        self
    }

    /// 与 `CallRetry::new(attempts).backoff(backoff)` 同一规则：`attempts` 含第一次，第 n 次失败后等 `backoff × n`，上游 `Retry-After` 更长时等它。
    /// 连接失败与 503、429、408 总是重发，超时与其余 5xx 只在幂等时重发，其余 4xx 不重发；剩余期限不够等下一次时停止。
    pub fn retry(mut self, attempts: u32, backoff: Duration) -> Self {
        self.attempts = attempts.max(1);
        self.backoff = backoff;
        self
    }

    /// GET、HEAD、OPTIONS、PUT、DELETE 本来就按幂等处理；POST、PATCH 带幂等键时调用它，超时与 5xx 也会重发。
    pub fn idempotent(mut self) -> Self {
        self.idempotent = true;
        self
    }

    /// 返回任何状态码的回包（含没有跟随的 3xx）；只有请求没能完成时返回错误。要把非 2xx 当错误用
    /// [`HttpRequest::receive_json`]，或在回包上调用 [`HttpResponse::error_for_status`]。
    pub async fn send(self) -> Result<HttpResponse, HttpClientError> {
        let method = self.method.clone();
        let mut request =
            self.builder
                .build()
                .map_err(|error| HttpClientError::InvalidRequest {
                    target: format!("{method} (unparsed url)"),
                    reason: std::error::Error::source(&error).map_or_else(
                        || "request could not be built".to_owned(),
                        |source| source.to_string(),
                    ),
                })?;
        let started = std::time::Instant::now();
        let target = target_of(&method, request.url());
        if let Some(reason) = self.build_error {
            return Err(HttpClientError::InvalidRequest { target, reason });
        }
        propagate(&self.client, request.headers_mut());
        let options = ExecutionOptions {
            response: self.response,
            redirect: self.redirect,
            proxy_url: self.proxy_url,
            no_proxy: self.no_proxy,
            protocol_retry: self.protocol_retry,
            connect_timeout: self.connect_timeout,
        };
        let mut attempt = 1;
        loop {
            let permit = match &self.circuit_breaker {
                Some((breaker, key)) => match breaker.check(key) {
                    Ok(permit) => Some((Arc::clone(breaker), key.as_str(), permit)),
                    Err(retry_after) => {
                        return Err(HttpClientError::CircuitOpen {
                            target,
                            retry_after,
                        });
                    }
                },
                None => None,
            };
            let Some(limit) = self.client.attempt_timeout(self.timeout) else {
                crate::http_client::trace::record_request(
                    method.as_str(),
                    &target,
                    Err("deadline_exceeded"),
                    attempt,
                    started,
                );
                return Err(HttpClientError::DeadlineExceeded { target });
            };
            let copy = request
                .try_clone()
                .ok_or_else(|| HttpClientError::InvalidRequest {
                    target: target.clone(),
                    reason: "a streaming body cannot be replayed".to_owned(),
                })?;
            let outcome = self.client.execute(copy, limit, &target, &options).await;
            if let Some((breaker, key, permit)) = permit {
                record_circuit_outcome(&breaker, key, &outcome);
                permit.settle();
            }
            let (class, asked) = match &outcome {
                Ok(response) => match status_class(response.status()) {
                    Some(class) => (class, response.retry_after()),
                    None => {
                        crate::http_client::trace::record_request(
                            method.as_str(),
                            &target,
                            Ok(response.status().as_u16()),
                            attempt,
                            started,
                        );
                        return outcome;
                    }
                },
                Err(error) => (error.class(), None),
            };
            // 上游 Retry-After 比退避长时照它等；比一次尝试的期限还长时交给 Task 级重试，不在本次调用里干等。
            let pause = self
                .backoff
                .saturating_mul(attempt)
                .max(asked.unwrap_or_default());
            if attempt >= self.attempts
                || asked.is_some_and(|asked| asked > limit)
                || !class.can_retry(self.idempotent)
                || !self.client.has_time_for(pause)
            {
                let status = match &outcome {
                    Ok(resp) => Ok(resp.status().as_u16()),
                    Err(_) => Err("error"),
                };
                crate::http_client::trace::record_request(
                    method.as_str(),
                    &target,
                    status,
                    attempt,
                    started,
                );
                return outcome;
            }
            tokio::time::sleep(pause).await;
            attempt += 1;
        }
    }

    /// 发出、要求 2xx 并按 JSON 解析回包；请求体用 [`HttpRequest::json`] 设置。
    pub async fn receive_json<T: DeserializeOwned>(self) -> Result<T, HttpClientError> {
        self.send().await?.require_success()?.json()
    }

    /// 发出、要求 2xx 并返回文本回包。
    pub async fn receive_text(self) -> Result<String, HttpClientError> {
        Ok(self.send().await?.require_success()?.text())
    }
}

fn record_circuit_outcome(
    breaker: &TargetCircuitBreaker,
    key: &str,
    outcome: &Result<HttpResponse, HttpClientError>,
) {
    match outcome {
        Ok(resp) if resp.status().is_server_error() || resp.status().as_u16() == 429 => {
            breaker.record_failure(key);
        }
        Ok(_) => breaker.record_success(key),
        Err(
            HttpClientError::Connect { .. }
            | HttpClientError::Timeout { .. }
            | HttpClientError::Transfer { .. }
            | HttpClientError::Busy { .. },
        ) => breaker.record_failure(key),
        Err(_) => {}
    }
}

/// 调用方显式设置的同名 header 优先。
fn propagate(client: &HttpClient, headers: &mut HeaderMap) {
    if let Some(value) = client
        .request_id()
        .map(str::to_owned)
        .or_else(kxed_core::audit::current_request_id)
        .and_then(|id| HeaderValue::from_str(&id).ok())
    {
        headers.entry(REQUEST_ID).or_insert(value);
    }
    if let Some(trace) = kxed_core::trace::current() {
        let value = trace.to_traceparent();
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.entry(TRACEPARENT).or_insert(value);
        }
    }
}
