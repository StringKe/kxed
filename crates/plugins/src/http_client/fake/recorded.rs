use bytes::Bytes;
use reqwest::header::HeaderMap;
use reqwest::Method;
use serde::de::DeserializeOwned;

/// fake 收到的一次请求：方法、完整 URL、调用方与框架加上的 header（`x-request-id`、`traceparent`）和请求体。
/// User-Agent 由连接池在发出时补上，不在这里。
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    method: Method,
    url: String,
    headers: HeaderMap,
    body: Bytes,
}

impl RecordedRequest {
    pub(crate) fn of(request: &reqwest::Request) -> Self {
        let body = request
            .body()
            .and_then(reqwest::Body::as_bytes)
            .map(Bytes::copy_from_slice)
            .unwrap_or_default();
        Self {
            method: request.method().clone(),
            url: request.url().to_string(),
            headers: request.headers().clone(),
            body,
        }
    }

    pub fn method(&self) -> &Method {
        &self.method
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// 方法相同且 URL 匹配 `pattern`（与 [`HttpFake::route`](crate::http_client::HttpFake::route) 同一种 `*` 通配）。
    pub fn is(&self, method: Method, pattern: &str) -> bool {
        self.method == method && super::glob(pattern, &self.url)
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// 不存在或不是可见 ASCII 时返回 `None`。
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json<T: DeserializeOwned>(&self) -> serde_json::Result<T> {
        serde_json::from_slice(&self.body)
    }
}
