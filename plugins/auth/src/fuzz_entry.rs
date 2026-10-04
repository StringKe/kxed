//! `fuzz/` 的入口：只转调认证层的 `Authorization: Bearer` 提取，不变式由 fuzz target 断言。

use crate::layer::{bearer_token, Rejection};
use axum::extract::Request;
use axum::http::HeaderMap;

/// `Ok(None)` 是没有本层凭据；`Err` 给出拒绝类别。
pub fn bearer(headers: &HeaderMap, max_bytes: usize) -> Result<Option<String>, &'static str> {
    let mut request = Request::new(axum::body::Body::empty());
    *request.headers_mut() = headers.clone();
    bearer_token(&request, max_bytes)
        .map(|token| token.map(str::to_string))
        .map_err(|rejection| match rejection {
            Rejection::BadRequest => "bad_request",
            Rejection::Unauthorized => "unauthorized",
            Rejection::Conflict => "conflict",
            Rejection::Unavailable => "unavailable",
        })
}
