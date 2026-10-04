//! `fuzz/` 的入口：只转调 CSRF 同源判定与 Origin 白名单比对，不变式由 fuzz target 断言。

use axum::http::{HeaderMap, HeaderValue, Uri};

/// `Origin` 与请求的 `Host`（缺省时取 URI authority）是否同源。
pub fn same_origin(origin: &HeaderValue, headers: &HeaderMap, uri: &Uri) -> bool {
    crate::same_origin::same_origin(origin, headers, uri)
}

/// `Origin` 是否逐字节命中配置的白名单。
pub fn listed(origin: &HeaderValue, allowed: &[String]) -> bool {
    crate::same_origin::listed(origin, allowed)
}
