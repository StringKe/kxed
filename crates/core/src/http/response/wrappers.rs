//! 常用响应包装器（`Html` / `Redirect` / `AppendHeaders`）与元组 `IntoResponse` 实现。

use super::{
    IntoResponse, IntoResponseParts, Parts, ResponseParts, is_construction_failure,
    mark_construction_failure,
};
use crate::http::body::{Body, Response};
use http::StatusCode;
use http::header::{self, CONTENT_TYPE, HeaderName, HeaderValue, LOCATION};

/// 追加响应头（使用 `HeaderMap::append` 而非覆盖，适用于多个 `Set-Cookie` 等场景）。
#[derive(Clone, Copy, Debug)]
pub struct AppendHeaders<I>(pub I);

impl<I, K, V> IntoResponseParts for AppendHeaders<I>
where
    I: IntoIterator<Item = (K, V)>,
    K: TryInto<HeaderName>,
    K::Error: std::fmt::Display,
    V: TryInto<HeaderValue>,
    V::Error: std::fmt::Display,
{
    type Error = (StatusCode, String);

    fn into_response_parts(self, mut res: ResponseParts) -> Result<ResponseParts, Self::Error> {
        for (k, v) in self.0 {
            let name = k
                .try_into()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            let value = v
                .try_into()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            res.headers_mut().append(name, value);
        }
        Ok(res)
    }
}

impl<I> IntoResponse for AppendHeaders<I>
where
    Self: IntoResponseParts,
{
    fn into_response(self) -> Response {
        (self, ()).into_response()
    }
}

impl<R: IntoResponse> IntoResponse for (StatusCode, R) {
    fn into_response(self) -> Response {
        let mut res = self.1.into_response();
        if is_construction_failure(&res) {
            return res;
        }
        *res.status_mut() = self.0;
        res
    }
}

impl<R: IntoResponse> IntoResponse for (Parts, R) {
    fn into_response(self) -> Response {
        let mut res = self.1.into_response();
        if is_construction_failure(&res) {
            return res;
        }
        *res.status_mut() = self.0.status;
        *res.version_mut() = self.0.version;
        res.headers_mut().extend(self.0.headers);
        res.extensions_mut().extend(self.0.extensions);
        res
    }
}

impl<T1: IntoResponseParts, R: IntoResponse> IntoResponse for (T1, R) {
    fn into_response(self) -> Response {
        let res = self.1.into_response();
        if is_construction_failure(&res) {
            return res;
        }
        let parts = ResponseParts { res };
        match self.0.into_response_parts(parts) {
            Ok(parts) => parts.res,
            Err(err) => mark_construction_failure(err.into_response()),
        }
    }
}

impl<T1: IntoResponseParts, R: IntoResponse> IntoResponse for (StatusCode, T1, R) {
    fn into_response(self) -> Response {
        (self.0, (self.1, self.2)).into_response()
    }
}

impl<T1: IntoResponseParts, T2: IntoResponseParts, R: IntoResponse> IntoResponse for (T1, T2, R) {
    fn into_response(self) -> Response {
        (self.0, (self.1, self.2)).into_response()
    }
}

impl<T1: IntoResponseParts, T2: IntoResponseParts, R: IntoResponse> IntoResponse
    for (StatusCode, T1, T2, R)
{
    fn into_response(self) -> Response {
        (self.0, (self.1, (self.2, self.3))).into_response()
    }
}

impl<T1, T2, T3, R> IntoResponse for (T1, T2, T3, R)
where
    T1: IntoResponseParts,
    T2: IntoResponseParts,
    T3: IntoResponseParts,
    R: IntoResponse,
{
    fn into_response(self) -> Response {
        (self.0, (self.1, (self.2, self.3))).into_response()
    }
}

impl<T1, T2, T3, R> IntoResponse for (StatusCode, T1, T2, T3, R)
where
    T1: IntoResponseParts,
    T2: IntoResponseParts,
    T3: IntoResponseParts,
    R: IntoResponse,
{
    fn into_response(self) -> Response {
        (self.0, (self.1, (self.2, (self.3, self.4)))).into_response()
    }
}

/// HTML 响应包装器，自动设置 `Content-Type: text/html; charset=utf-8`。
#[derive(Clone, Copy, Debug)]
pub struct Html<T>(pub T);

impl<T: Into<Body>> IntoResponse for Html<T> {
    fn into_response(self) -> Response {
        let mut res = Response::new(self.0.into());
        res.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        res
    }
}

/// HTTP 重定向响应。
#[derive(Clone, Debug)]
pub struct Redirect {
    status: StatusCode,
    location: HeaderValue,
}

impl Redirect {
    pub fn to(uri: &str) -> Self {
        Self::with_status(StatusCode::SEE_OTHER, uri)
    }

    pub fn temporary(uri: &str) -> Self {
        Self::with_status(StatusCode::TEMPORARY_REDIRECT, uri)
    }

    pub fn permanent(uri: &str) -> Self {
        Self::with_status(StatusCode::PERMANENT_REDIRECT, uri)
    }

    pub fn found(uri: &str) -> Self {
        Self::with_status(StatusCode::FOUND, uri)
    }

    fn with_status(status: StatusCode, uri: &str) -> Self {
        let location =
            HeaderValue::try_from(uri).expect("redirect URI must be a valid header value");
        Self { status, location }
    }
}

impl IntoResponse for Redirect {
    fn into_response(self) -> Response {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = self.status;
        res.headers_mut().insert(LOCATION, self.location);
        res.headers_mut().remove(header::CONTENT_TYPE);
        res
    }
}

impl<F> IntoResponse for kxed_view_core::CompiledView<F>
where
    F: Fn(kxed_view_core::EvalMode<'_, '_>),
{
    fn into_response(self) -> Response {
        use kxed_view_core::RenderSsrExt as _;
        Html(self.render_to_clean_string()).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::to_bytes;
    use kxed_view_core::{CompiledView, EvalMode, WireTemplateId};

    #[tokio::test]
    async fn compiled_view_into_response_returns_clean_utf8_html() {
        let view = CompiledView::new(WireTemplateId(1), &["<p>ok</p>"], 0, |mode| {
            if let EvalMode::Ssr(sink) = mode {
                if sink.should_emit_anchors() {
                    sink.buf.push_static("<!--kx:t-->");
                }
                sink.buf.push_static("<p>ok</p>");
            }
        });
        let response = view.into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(CONTENT_TYPE),
            Some(&HeaderValue::from_static("text/html; charset=utf-8"))
        );
        let body = to_bytes(response.into_body(), 1024).await.expect("body");
        assert_eq!(body.as_ref(), b"<p>ok</p>");
    }
}
