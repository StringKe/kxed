//! 原始请求 URI 提取器：优先取 `OriginalUri`（路由嵌套前的完整原始路径与查询串），回退 `request.uri()`，供 HMAC 验签与路径安全校验复用。

use super::canonical_path;
use crate::AppErr;
use crate::http::extract::{FromRequestParts, OriginalUri};
use crate::http::request::Parts;
use crate::http::{Request, Uri};
use std::borrow::Cow;
use std::convert::Infallible;

/// 未经路由解码的原始请求 URI，常用于原始路径与原始查询串的 HMAC 验签及路径防穿越校验。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawRequestUri(Uri);

impl RawRequestUri {
    /// 从 `Parts` 提取原始 URI（优先读取 `OriginalUri`，缺失时回退 `parts.uri`）。
    pub fn from_parts(parts: &Parts) -> Self {
        let uri = parts
            .extensions
            .get::<OriginalUri>()
            .map(|original| original.0.clone())
            .unwrap_or_else(|| parts.uri.clone());
        Self(uri)
    }

    /// 从完整请求提取原始 URI。
    pub fn from_request<B>(request: &Request<B>) -> Self {
        let uri = request
            .extensions()
            .get::<OriginalUri>()
            .map(|original| original.0.clone())
            .unwrap_or_else(|| request.uri().clone());
        Self(uri)
    }

    /// 底层原始 `Uri` 引用。
    pub fn as_uri(&self) -> &Uri {
        &self.0
    }

    /// 取出底层原始 `Uri`。
    pub fn into_uri(self) -> Uri {
        self.0
    }

    /// 原始未解码路径段（保留 `%XX` 百分号编码与原始大小写）。
    pub fn raw_path(&self) -> &str {
        self.0.path()
    }

    /// 原始未解码查询串（不含前导 `?`）。
    pub fn raw_query(&self) -> Option<&str> {
        self.0.query()
    }

    /// 原始未解码的 `path[?query]` 文本，直接用于按原始 URI 计算签名。
    pub fn path_and_query(&self) -> &str {
        self.0
            .path_and_query()
            .map(|value| value.as_str())
            .unwrap_or_else(|| self.0.path())
    }

    /// 按框架统一规则规范化路径；包含 `.`、`..`、`//`、编码斜杠 `%2F` 或非法 UTF-8 时返回 `None`。
    pub fn canonical_path(&self) -> Option<Cow<'_, str>> {
        canonical_path(self.raw_path())
    }

    /// 要求原始路径通过规范化与防穿越校验，失败返回 `400 bad_request`。
    pub fn require_canonical_path(&self) -> Result<Cow<'_, str>, AppErr> {
        self.canonical_path()
            .ok_or_else(|| AppErr::bad_request("request path is invalid or contains traversal"))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RawRequestUri {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::from_parts(parts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::body::Body;

    #[test]
    fn prefers_original_uri_and_preserves_encoded_path_and_query() {
        let mut request = Request::builder()
            .uri("/nested/a%20b?b=2&a=1%2B1")
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(OriginalUri(Uri::from_static(
                "/prefix/nested/a%20b?b=2&a=1%2B1",
            )));

        let raw = RawRequestUri::from_request(&request);
        assert_eq!(raw.raw_path(), "/prefix/nested/a%20b");
        assert_eq!(raw.raw_query(), Some("b=2&a=1%2B1"));
        assert_eq!(raw.path_and_query(), "/prefix/nested/a%20b?b=2&a=1%2B1");
        assert_eq!(raw.canonical_path().as_deref(), Some("/prefix/nested/a b"));
    }

    #[test]
    fn rejects_traversal_and_encoded_slash() {
        for bad in [
            "/files/../secret",
            "/files/%2e%2e/secret",
            "/a%2fb",
            "/a//b",
        ] {
            let request = Request::builder().uri(bad).body(Body::empty()).unwrap();
            let raw = RawRequestUri::from_request(&request);
            assert!(raw.canonical_path().is_none(), "{bad}");
            assert!(raw.require_canonical_path().is_err(), "{bad}");
        }
    }
}
