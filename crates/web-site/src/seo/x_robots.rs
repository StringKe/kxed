use axum::extract::Request;
use axum::http::header::{HeaderName, InvalidHeaderValue};
use axum::http::HeaderValue;
use axum::response::Response;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

/// `X-Robots-Tag` 响应头辅助，便于对非公开路由、接口或预发环境声明索引限制。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XRobotsTag(HeaderValue);

impl XRobotsTag {
    pub fn new(directives: impl AsRef<str>) -> Result<Self, InvalidHeaderValue> {
        HeaderValue::from_str(directives.as_ref()).map(Self)
    }

    pub fn noindex() -> Self {
        Self(HeaderValue::from_static("noindex"))
    }

    pub fn noindex_nofollow() -> Self {
        Self(HeaderValue::from_static("noindex, nofollow"))
    }

    pub fn none() -> Self {
        Self(HeaderValue::from_static("none"))
    }

    pub fn as_header_value(&self) -> &HeaderValue {
        &self.0
    }

    /// 构造可挂载到 Axum / `kxed::http::Router` 的中间件层。
    pub fn layer(self) -> XRobotsTagLayer {
        XRobotsTagLayer { value: self.0 }
    }
}

/// 为下游所有响应附加 `X-Robots-Tag` 头的 Tower / Axum `Layer`。
#[derive(Clone, Debug)]
pub struct XRobotsTagLayer {
    value: HeaderValue,
}

impl<S> Layer<S> for XRobotsTagLayer {
    type Service = XRobotsTagService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        XRobotsTagService {
            inner,
            value: self.value.clone(),
        }
    }
}

/// [`XRobotsTagLayer`] 生成的中间件服务。
#[derive(Clone, Debug)]
pub struct XRobotsTagService<S> {
    inner: S,
    value: HeaderValue,
}

impl<S> Service<Request> for XRobotsTagService<S>
where
    S: Service<Request, Response = Response> + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let value = self.value.clone();
        let fut = self.inner.call(request);
        Box::pin(async move {
            let mut response = fut.await?;
            response.headers_mut().insert(X_ROBOTS_TAG, value);
            Ok(response)
        })
    }
}
