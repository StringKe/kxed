use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{
    CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH, TRANSFER_ENCODING,
};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use serde::Serialize;

/// 带弱 ETag 的 JSON 响应：ETag 取序列化后 body 的 blake3，同一份数据得到同一个值。
/// GET 与 HEAD 请求的 `If-None-Match` 命中时框架改回 304、不带 body；其他方法照常返回 200。
///
/// ```
/// use kxed::http::Etagged;
/// use kxed::prelude::*;
///
/// #[derive(Serialize)]
/// struct Price {
///     sku: String,
///     cents: u64,
/// }
///
/// async fn price(Path(sku): Path<String>) -> Etagged<Price> {
///     Etagged(Price { sku, cents: 1999 })
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Etagged<T>(pub T);

impl<T: Serialize> IntoResponse for Etagged<T> {
    fn into_response(self) -> Response {
        let body = match serde_json::to_vec(&self.0) {
            Ok(body) => body,
            Err(error) => {
                return AppErr::wiring(format_args!(
                    "Etagged body could not be serialized: {error}"
                ))
                .with_code("encode_failed")
                .into_response()
            }
        };
        let tag = weak_tag(&body);
        let mut response = (
            [(CONTENT_TYPE, HeaderValue::from_static("application/json"))],
            body,
        )
            .into_response();
        response.headers_mut().insert(ETAG, tag.clone());
        response.extensions_mut().insert(Validator(tag));
        response
    }
}

/// 只认 `Etagged` 自己写下的值：handler 手写的 `ETag` 头不经过框架的 304 判定。
#[derive(Clone)]
struct Validator(HeaderValue);

pub(super) fn attach_weak_etag(response: &mut Response, body: &[u8]) {
    let tag = weak_tag(body);
    response.headers_mut().insert(ETAG, tag.clone());
    response.extensions_mut().insert(Validator(tag));
}

fn weak_tag(body: &[u8]) -> HeaderValue {
    let hash = blake3::hash(body);
    let hex = hash.to_hex();
    let tag = format!("W/\"{}\"", &hex.as_str()[..32]);
    HeaderValue::from_str(&tag).expect("a hex entity tag is a valid header value")
}

/// GET 与 HEAD 请求带来的 `If-None-Match`，准入时取下，响应产生后与 `Etagged` 的 ETag 比较。
pub(super) struct IfNoneMatch(Vec<HeaderValue>);

impl IfNoneMatch {
    pub(super) fn of(request: &Request) -> Option<Self> {
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return None;
        }
        let values: Vec<HeaderValue> = request
            .headers()
            .get_all(IF_NONE_MATCH)
            .iter()
            .cloned()
            .collect();
        (!values.is_empty()).then_some(Self(values))
    }

    /// 命中时返回 304 与原响应的 body，body 由调用方在 handler 作用域内析构；304 保留 ETag、Vary、Cache-Control 与 Set-Cookie 等头，去掉描述 body 的头。
    pub(super) fn revalidate(self, response: Response) -> (Response, Option<Body>) {
        let hit = response.status().is_success()
            && response
                .extensions()
                .get::<Validator>()
                .is_some_and(|validator| self.matches(&validator.0));
        if !hit {
            return (response, None);
        }
        let (mut parts, body) = response.into_parts();
        parts.status = StatusCode::NOT_MODIFIED;
        for name in [
            CONTENT_TYPE,
            CONTENT_LENGTH,
            CONTENT_ENCODING,
            TRANSFER_ENCODING,
        ] {
            parts.headers.remove(name);
        }
        (Response::from_parts(parts, Body::empty()), Some(body))
    }

    /// RFC 9110 的弱比较：去掉 `W/` 后比较带引号的值，`*` 匹配任何现有表示。
    fn matches(&self, tag: &HeaderValue) -> bool {
        let Ok(tag) = tag.to_str() else {
            return false;
        };
        let ours = opaque(tag);
        self.0
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .any(|candidate| candidate == "*" || opaque(candidate) == ours)
    }
}

fn opaque(tag: &str) -> &str {
    tag.strip_prefix("W/").unwrap_or(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conditional(method: Method, values: &[&str]) -> Option<IfNoneMatch> {
        let mut request = Request::builder().method(method).uri("/");
        for value in values {
            request = request.header(IF_NONE_MATCH, *value);
        }
        IfNoneMatch::of(&request.body(Body::empty()).unwrap())
    }

    fn tag_of(response: &Response) -> String {
        response.headers()[ETAG].to_str().unwrap().to_owned()
    }

    #[test]
    fn the_tag_is_weak_and_follows_the_serialized_body() {
        let first = Etagged(serde_json::json!({ "a": 1 })).into_response();
        let same = Etagged(serde_json::json!({ "a": 1 })).into_response();
        let other = Etagged(serde_json::json!({ "a": 2 })).into_response();
        assert!(tag_of(&first).starts_with("W/\""), "{}", tag_of(&first));
        assert_eq!(tag_of(&first), tag_of(&same));
        assert_ne!(tag_of(&first), tag_of(&other));
        assert_eq!(first.headers()[CONTENT_TYPE], "application/json");
    }

    #[test]
    fn a_listed_strong_weak_or_wildcard_tag_hits_and_other_methods_are_not_checked() {
        let tag = tag_of(&Etagged(1).into_response());
        let strong = tag.trim_start_matches("W/").to_owned();
        for listed in [tag.as_str(), strong.as_str(), "*"] {
            let request = conditional(Method::GET, &["\"other\"", listed]).unwrap();
            let (response, body) = request.revalidate(Etagged(1).into_response());
            assert_eq!(response.status(), StatusCode::NOT_MODIFIED, "{listed}");
            assert!(body.is_some());
            assert!(response.headers().get(CONTENT_TYPE).is_none());
            assert_eq!(tag_of(&response), tag);
        }
        let missed = conditional(Method::HEAD, &["W/\"other\", \"x\""]).unwrap();
        let (response, body) = missed.revalidate(Etagged(1).into_response());
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body.is_none());
        assert!(conditional(Method::POST, &[tag.as_str()]).is_none());
        assert!(conditional(Method::GET, &[]).is_none());
    }

    #[test]
    fn a_handwritten_etag_header_is_left_to_the_handler() {
        let request = conditional(Method::GET, &["\"v1\""]).unwrap();
        let handwritten = ([(ETAG, "\"v1\"")], "body").into_response();
        let (response, _) = request.revalidate(handwritten);
        assert_eq!(response.status(), StatusCode::OK);
    }
}
