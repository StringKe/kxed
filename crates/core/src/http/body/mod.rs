//! 统一 HTTP 流式消息体、请求/响应类型别名与请求体大小上限。

#[cfg(test)]
mod tests;

use super::middleware::{BoxHttpService, Middleware};
use super::response::IntoResponse;
use crate::handler::AppErr;
pub use bytes::Bytes;
use bytes::BytesMut;
use futures_util::{Stream, TryStreamExt};
use http::{StatusCode, Uri};
use http_body::{Body as HttpBody, Frame, SizeHint};
use http_body_util::{BodyExt, Empty, Full, Limited, StreamBody, combinators::UnsyncBoxBody};
use std::borrow::Cow;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

/// 通用异步错误类型。
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// 统一 HTTP 请求类型（默认体类型为 [`Body`]，兼容 `Request::builder()` 与 `Request<T>`）。
pub type Request<T = Body> = http::Request<T>;

/// 统一 HTTP 响应类型（默认体类型为 [`Body`]，兼容 `Response::builder()` 与 `Response<T>`）。
pub type Response<T = Body> = http::Response<T>;

/// 默认请求体字节上限（2 MiB）。
pub const DEFAULT_BODY_LIMIT: usize = 2 * 1024 * 1024;

/// 挂在请求扩展上的请求体字节上限；未设置时提取器兜底为 [`DEFAULT_BODY_LIMIT`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyLimit(pub usize);

impl BodyLimit {
    /// 构造强制执行请求体字节上限的中间件（等价于 `DefaultBodyLimit::max`）：
    /// 预检 `Content-Length > max_bytes` 直接返回 413 `invalid_body`，并把请求体包装为 `Limited` 强制截断。
    pub fn layer(max_bytes: usize) -> BodyLimitLayer {
        BodyLimitLayer { max_bytes }
    }
}

impl Default for BodyLimit {
    fn default() -> Self {
        Self(DEFAULT_BODY_LIMIT)
    }
}

/// 强制限制请求体字节数的 HTTP 中间件，同时覆盖提取器与直接消费 `Body` 流的 handler。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyLimitLayer {
    max_bytes: usize,
}

impl Middleware for BodyLimitLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let max_bytes = self.max_bytes;
        BoxHttpService::from_fn(move |mut req: Request| {
            let next = next.clone();
            async move {
                if let Some(len) = req
                    .headers()
                    .get(http::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    && len > max_bytes as u64
                {
                    return BodyLimitError::TooLarge { limit: max_bytes }
                        .into_app_err()
                        .into_response();
                }
                req.extensions_mut().insert(BodyLimit(max_bytes));
                let (parts, body) = req.into_parts();
                let limited = Body::new(Limited::new(body, max_bytes));
                let req = Request::from_parts(parts, limited);
                next.call(req).await
            }
        })
    }
}

/// 连接对端地址等信息，由连接驱动层注入请求扩展。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectInfo<T>(pub T);

/// 路由器匹配到的路径模板（如 `/users/{id}`），供日志与指标使用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchedPath(pub Arc<str>);

impl MatchedPath {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 路由匹配前的原始请求 URI。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalUri(pub Uri);

impl std::ops::Deref for OriginalUri {
    type Target = Uri;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// 收集请求体时可能触发的错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BodyLimitError {
    #[error("request body exceeded limit of {limit} bytes")]
    TooLarge { limit: usize },
    #[error("failed to read request body: {0}")]
    Read(#[source] BoxError),
}

impl BodyLimitError {
    pub fn into_app_err(self) -> AppErr {
        match self {
            Self::TooLarge { limit } => AppErr::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("request body exceeded limit of {limit} bytes"),
            )
            .with_code("invalid_body"),
            Self::Read(error) => {
                AppErr::new(StatusCode::BAD_REQUEST, error.to_string()).with_code("invalid_body")
            }
        }
    }
}

/// 不透明的流式 HTTP 消息体，内部基于 `UnsyncBoxBody<Bytes, BoxError>`。
pub struct Body(UnsyncBoxBody<Bytes, BoxError>);

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Body").finish_non_exhaustive()
    }
}

impl Default for Body {
    fn default() -> Self {
        Self::empty()
    }
}

impl Body {
    pub fn empty() -> Self {
        Self(Empty::<Bytes>::new().map_err(never_to_box).boxed_unsync())
    }

    pub fn new<B>(body: B) -> Self
    where
        B: HttpBody<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        Self(body.map_err(Into::into).boxed_unsync())
    }

    pub fn from_stream<S, T, E>(stream: S) -> Self
    where
        S: Stream<Item = Result<T, E>> + Send + 'static,
        T: Into<Bytes> + 'static,
        E: Into<BoxError> + 'static,
    {
        let mapped = stream
            .map_ok(|chunk| Frame::data(chunk.into()))
            .map_err(Into::into);
        Self(StreamBody::new(mapped).boxed_unsync())
    }

    /// 将 [`Body`] 转为仅产出数据帧字节块的流，跳过 trailers；供流式上传与代理透传使用。
    pub fn into_data_stream(self) -> BodyDataStream {
        BodyDataStream(self.0)
    }

    /// 逐帧读取并累加字节数，超过 `max_bytes` 时立即截断返回 `BodyLimitError::TooLarge`。
    pub async fn collect_limited(mut self, max_bytes: usize) -> Result<Bytes, BodyLimitError> {
        let lower = self.0.size_hint().lower();
        if lower > max_bytes as u64 {
            return Err(BodyLimitError::TooLarge { limit: max_bytes });
        }
        let mut buf = BytesMut::with_capacity((lower as usize).min(max_bytes).min(64 * 1024));
        while let Some(frame) = self.0.frame().await {
            let frame = frame.map_err(|err| classify_body_error(err, max_bytes))?;
            if let Ok(data) = frame.into_data() {
                let next_len = buf.len().saturating_add(data.len());
                if next_len > max_bytes {
                    return Err(BodyLimitError::TooLarge { limit: max_bytes });
                }
                buf.extend_from_slice(&data);
            }
        }
        Ok(buf.freeze())
    }
}

/// [`Body::into_data_stream`] 返回的数据帧流。
pub struct BodyDataStream(UnsyncBoxBody<Bytes, BoxError>);

impl fmt::Debug for BodyDataStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyDataStream").finish_non_exhaustive()
    }
}

impl Stream for BodyDataStream {
    type Item = Result<Bytes, BoxError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match Pin::new(&mut self.0).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => {
                    if let Ok(data) = frame.into_data() {
                        return Poll::Ready(Some(Ok(data)));
                    }
                }
                Poll::Ready(Some(Err(err))) => return Poll::Ready(Some(Err(err))),
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

fn classify_body_error(err: BoxError, fallback_limit: usize) -> BodyLimitError {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(err.as_ref());
    while let Some(source) = current {
        if let Some(BodyLimitError::TooLarge { limit }) = source.downcast_ref::<BodyLimitError>() {
            return BodyLimitError::TooLarge { limit: *limit };
        }
        if source
            .downcast_ref::<http_body_util::LengthLimitError>()
            .is_some()
        {
            return BodyLimitError::TooLarge {
                limit: fallback_limit,
            };
        }
        current = source.source();
    }
    BodyLimitError::Read(err)
}

impl HttpBody for Body {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        Pin::new(&mut self.0).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.0.size_hint()
    }
}

fn never_to_box(never: std::convert::Infallible) -> BoxError {
    match never {}
}

impl From<()> for Body {
    fn from((): ()) -> Self {
        Self::empty()
    }
}

impl From<Bytes> for Body {
    fn from(bytes: Bytes) -> Self {
        if bytes.is_empty() {
            Self::empty()
        } else {
            Self(Full::new(bytes).map_err(never_to_box).boxed_unsync())
        }
    }
}

impl From<Vec<u8>> for Body {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from(Bytes::from(bytes))
    }
}

impl From<&'static [u8]> for Body {
    fn from(bytes: &'static [u8]) -> Self {
        Self::from(Bytes::from_static(bytes))
    }
}

impl From<Cow<'static, [u8]>> for Body {
    fn from(bytes: Cow<'static, [u8]>) -> Self {
        match bytes {
            Cow::Borrowed(slice) => Self::from(slice),
            Cow::Owned(vec) => Self::from(vec),
        }
    }
}

impl From<String> for Body {
    fn from(text: String) -> Self {
        Self::from(Bytes::from(text))
    }
}

impl From<&'static str> for Body {
    fn from(text: &'static str) -> Self {
        Self::from(Bytes::from_static(text.as_bytes()))
    }
}

impl From<Cow<'static, str>> for Body {
    fn from(text: Cow<'static, str>) -> Self {
        match text {
            Cow::Borrowed(slice) => Self::from(slice),
            Cow::Owned(owned) => Self::from(owned),
        }
    }
}

/// 按上限收集 `Body` 为连续字节切片。
pub async fn to_bytes(body: Body, limit: usize) -> Result<Bytes, BodyLimitError> {
    body.collect_limited(limit).await
}
