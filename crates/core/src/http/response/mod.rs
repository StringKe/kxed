//! 响应转换 trait（`IntoResponse` / `IntoResponseParts`）与基础类型实现。

mod wrappers;

pub use super::body::Response;
pub use super::extract::Json;
pub use ::http::response::Parts;
pub use wrappers::{AppendHeaders, Html, Redirect};

use super::body::Body;
use bytes::Bytes;
use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use http::{Extensions, HeaderMap, StatusCode};
use std::borrow::Cow;
use std::convert::Infallible;

/// 将类型转换为 HTTP [`Response`]。
pub trait IntoResponse {
    fn into_response(self) -> Response;
}

/// 响应构造或编码失败标记：附在 `Response::extensions` 上，阻止外层状态或响应头组合器覆盖错误响应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResponseConstructionFailure;

/// 为响应打上构造或编码失败标记，使外层 `(StatusCode, R)` 等组合器保留原错误状态与正文。
pub fn mark_construction_failure(mut res: Response) -> Response {
    res.extensions_mut().insert(ResponseConstructionFailure);
    res
}

/// 判断响应是否由构造或编码失败产生。
pub fn is_construction_failure(res: &Response) -> bool {
    res.extensions()
        .get::<ResponseConstructionFailure>()
        .is_some()
}

/// 向正在构造的响应追加头或扩展的中间容器。
#[derive(Debug)]
pub struct ResponseParts {
    pub(super) res: Response,
}

impl ResponseParts {
    pub fn headers(&self) -> &HeaderMap {
        self.res.headers()
    }

    pub fn headers_mut(&mut self) -> &mut HeaderMap {
        self.res.headers_mut()
    }

    pub fn extensions(&self) -> &Extensions {
        self.res.extensions()
    }

    pub fn extensions_mut(&mut self) -> &mut Extensions {
        self.res.extensions_mut()
    }
}

/// 向响应附加头或扩展（不替换响应体）。
pub trait IntoResponseParts {
    type Error: IntoResponse;

    fn into_response_parts(self, res: ResponseParts) -> Result<ResponseParts, Self::Error>;
}

impl IntoResponse for Response {
    fn into_response(self) -> Response {
        self
    }
}

impl IntoResponse for () {
    fn into_response(self) -> Response {
        Response::new(Body::empty())
    }
}

impl IntoResponse for Infallible {
    fn into_response(self) -> Response {
        match self {}
    }
}

impl IntoResponse for Body {
    fn into_response(self) -> Response {
        Response::new(self)
    }
}

impl IntoResponse for StatusCode {
    fn into_response(self) -> Response {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = self;
        res
    }
}

fn text_response(body: Body) -> Response {
    let mut res = Response::new(body);
    res.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    res
}

fn octet_response(body: Body) -> Response {
    let mut res = Response::new(body);
    res.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    res
}

impl IntoResponse for &'static str {
    fn into_response(self) -> Response {
        text_response(Body::from(self))
    }
}

impl IntoResponse for String {
    fn into_response(self) -> Response {
        text_response(Body::from(self))
    }
}

impl IntoResponse for Cow<'static, str> {
    fn into_response(self) -> Response {
        text_response(Body::from(self))
    }
}

impl IntoResponse for &'static [u8] {
    fn into_response(self) -> Response {
        octet_response(Body::from(self))
    }
}

impl IntoResponse for Vec<u8> {
    fn into_response(self) -> Response {
        octet_response(Body::from(self))
    }
}

impl IntoResponse for Cow<'static, [u8]> {
    fn into_response(self) -> Response {
        octet_response(Body::from(self))
    }
}

impl IntoResponse for Bytes {
    fn into_response(self) -> Response {
        octet_response(Body::from(self))
    }
}

impl IntoResponse for HeaderMap {
    fn into_response(self) -> Response {
        let mut res = Response::new(Body::empty());
        *res.headers_mut() = self;
        res
    }
}

impl IntoResponse for Extensions {
    fn into_response(self) -> Response {
        let mut res = Response::new(Body::empty());
        *res.extensions_mut() = self;
        res
    }
}

impl<T: IntoResponse, E: IntoResponse> IntoResponse for Result<T, E> {
    fn into_response(self) -> Response {
        match self {
            Ok(ok) => ok.into_response(),
            Err(err) => err.into_response(),
        }
    }
}

impl<T: IntoResponse> IntoResponse for Option<T> {
    fn into_response(self) -> Response {
        match self {
            Some(value) => value.into_response(),
            None => ().into_response(),
        }
    }
}

impl IntoResponseParts for HeaderMap {
    type Error = Infallible;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        res.headers_mut().extend(self);
        Ok(res)
    }
}

impl IntoResponseParts for Extensions {
    type Error = Infallible;

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        res.extensions_mut().extend(self);
        Ok(res)
    }
}

impl<T: IntoResponseParts> IntoResponseParts for Option<T> {
    type Error = T::Error;

    fn into_response_parts(self, res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        match self {
            Some(parts) => parts.into_response_parts(res),
            None => Ok(res),
        }
    }
}

impl<K, V, const N: usize> IntoResponseParts for [(K, V); N]
where
    K: TryInto<HeaderName>,
    K::Error: std::fmt::Display,
    V: TryInto<HeaderValue>,
    V::Error: std::fmt::Display,
{
    type Error = (StatusCode, String);

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        for (k, v) in self {
            let name = k
                .try_into()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            let value = v
                .try_into()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            res.headers_mut().insert(name, value);
        }
        Ok(res)
    }
}

impl<K, V, const N: usize> IntoResponse for [(K, V); N]
where
    K: TryInto<HeaderName>,
    K::Error: std::fmt::Display,
    V: TryInto<HeaderValue>,
    V::Error: std::fmt::Display,
{
    fn into_response(self) -> Response {
        (self, ()).into_response()
    }
}
