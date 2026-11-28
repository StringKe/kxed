use super::{HttpClient, HttpResponse};
use crate::http_client::error::status_class;
use crate::http_client::HttpClientError;
use bytes::Bytes;
use kxed_core::CallFailure;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::time::Duration;

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
const TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");
const MAX_WORD_BYTES: usize = 15;
/// 英文词里连续的辅音字母（`y` 计作元音）很少超过 4 个。
const MAX_CONSONANT_RUN: usize = 4;

/// 一次出站请求的写法：`ctx.http()?.post(url).json(&order).retry(3, backoff).receive_json::<Reply>().await?`。
#[must_use = "an outbound request does nothing until it is sent"]
pub struct HttpRequest {
    client: HttpClient,
    method: Method,
    builder: RequestBuilder,
    timeout: Option<Duration>,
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

    pub fn body(self, body: impl Into<Bytes>) -> Self {
        let body: Bytes = body.into();
        self.map(|builder| builder.body(body))
    }

    /// 本次调用每次尝试的期限，替代 `http_client.timeout`；仍受请求剩余时间约束。
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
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

    /// 返回任何状态码的回包（含没有跟随的跨 origin 3xx）；只有请求没能完成时返回错误。要把非 2xx 当错误用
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
        let target = target_of(&method, request.url());
        propagate(&self.client, request.headers_mut());
        let mut attempt = 1;
        loop {
            let Some(limit) = self.client.attempt_timeout(self.timeout) else {
                return Err(HttpClientError::DeadlineExceeded { target });
            };
            let copy = request
                .try_clone()
                .ok_or_else(|| HttpClientError::InvalidRequest {
                    target: target.clone(),
                    reason: "a streaming body cannot be replayed".to_owned(),
                })?;
            let outcome = self.client.execute(copy, limit, &target).await;
            let (class, asked) = match &outcome {
                Ok(response) => match status_class(response.status()) {
                    Some(class) => (class, response.retry_after()),
                    None => return outcome,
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

/// 日志与错误里的定位只到 host 与路径模板：query 可能带签名或令牌，webhook 也常把令牌放进路径段。
fn target_of(method: &Method, url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let path: String = match url.path_segments() {
        Some(segments) => segments
            .map(|segment| format!("/{}", path_template(segment)))
            .collect(),
        None => "/{redacted}".to_owned(),
    };
    format!("{method} {host}{port}{path}")
}

/// 保留像英文词的小写词段、数字 id 与 `v1`、`sha256` 这类短段；令牌多是长串、大小写混合、带编码字符或字母数字交错，只记长度。
fn path_template(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let words = bytes.len() <= 32 && segment.split(['-', '_', '.']).all(looks_like_word);
    let id = !bytes.is_empty() && bytes.len() <= 20 && bytes.iter().all(u8::is_ascii_digit);
    let version = bytes.len() <= 8
        && bytes.iter().any(u8::is_ascii_digit)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && alternations(bytes) <= 1
        && segment
            .split(|character: char| character.is_ascii_digit())
            .all(looks_like_word);
    if words || id || version {
        segment.to_owned()
    } else {
        format!("{{{} bytes}}", bytes.len())
    }
}

/// 全小写且不超过 15 个字母；5 个字母以上的还要至少五分之一是元音、连续辅音不超过 4 个，随机小写串多数过不了。
fn looks_like_word(part: &str) -> bool {
    let bytes = part.as_bytes();
    if bytes.len() > MAX_WORD_BYTES || !bytes.iter().all(u8::is_ascii_lowercase) {
        return false;
    }
    if bytes.len() < 5 {
        return true;
    }
    let vowel = |byte: &u8| matches!(byte, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
    let vowels = bytes.iter().filter(|&byte| vowel(byte)).count();
    let longest = bytes.split(vowel).map(<[u8]>::len).max().unwrap_or(0);
    vowels * 5 >= bytes.len() && longest <= MAX_CONSONANT_RUN
}

/// 字母与数字之间切换的次数：`sha256` 是 1，`3f2a9c0d` 是 7。
fn alternations(bytes: &[u8]) -> usize {
    bytes
        .windows(2)
        .filter(|pair| pair[0].is_ascii_digit() != pair[1].is_ascii_digit())
        .count()
}

/// 调用方显式设置的同名 header 优先。
fn propagate(client: &HttpClient, headers: &mut HeaderMap) {
    if let Some(value) = client
        .request_id()
        .and_then(|id| HeaderValue::from_str(id).ok())
    {
        headers.entry(REQUEST_ID).or_insert(value);
    }
    if let Some(trace) = kxed_core::trace::current() {
        let value = format!(
            "00-{}-{}-{:02x}",
            hex(&trace.trace_id),
            hex(&trace.span_id),
            trace.flags
        );
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.entry(TRACEPARENT).or_insert(value);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_keep_host_and_path_but_drop_query_and_credentials() {
        let url =
            reqwest::Url::parse("https://user:secret@api.example.com/v1/rate?token=abc").unwrap();
        assert_eq!(target_of(&Method::GET, &url), "GET api.example.com/v1/rate");
    }

    #[test]
    fn path_segments_that_look_like_tokens_keep_only_their_length() {
        let cases = [
            (
                "https://hooks.slack.com/services/T0AB12CD3/B0EF45GH6/xYz9AbCdEfGhIjKlMnOpQrSt",
                "POST hooks.slack.com/services/{9 bytes}/{9 bytes}/{24 bytes}",
            ),
            (
                "https://discord.com:8443/api/webhooks/123456789012345678/AbC-dEf_ghI",
                "POST discord.com:8443/api/webhooks/123456789012345678/{11 bytes}",
            ),
            (
                "https://api.telegram.org/bot123456:ABC-DEF/sendMessage",
                "POST api.telegram.org/{17 bytes}/{11 bytes}",
            ),
            (
                "https://example.com/hooks/3f2a9c0d1e7b4a5f",
                "POST example.com/hooks/{16 bytes}",
            ),
            (
                "https://example.com/hooks/qwhzkfmrtpxbnlvd/notifications",
                "POST example.com/hooks/{16 bytes}/notifications",
            ),
            (
                "https://api.example.com/v1/payment_intents/checkout-sessions",
                "POST api.example.com/v1/payment_intents/checkout-sessions",
            ),
            ("https://example.com/", "POST example.com/"),
            (
                "https://example.com/hooks/abcdefghijklmno-pqrstuvwxyzabcd",
                "POST example.com/hooks/{31 bytes}",
            ),
            (
                "https://example.com/hooks/3f2a9c0d/kqzvhtrw",
                "POST example.com/hooks/{8 bytes}/{8 bytes}",
            ),
            (
                "https://api.example.com/v2/oauth2/sha256/index.html",
                "POST api.example.com/v2/oauth2/sha256/index.html",
            ),
        ];
        for (url, target) in cases {
            let url = reqwest::Url::parse(url).unwrap();
            assert_eq!(target_of(&Method::POST, &url), target);
        }
    }

    #[test]
    fn hex_is_lowercase_and_zero_padded() {
        assert_eq!(hex(&[0, 10, 255]), "000aff");
    }
}
