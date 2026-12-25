//! 基于 `multer 3` 的原生 `Multipart` 提取器：解析失败返回带 `error` 码的 JSON `AppErr`，`next_part` 按 [`FileRule`] 限制大小、个数与类型。

mod file;
mod rule;
#[cfg(test)]
mod tests;

pub use file::{FilePart, FormPart, detect_mime};
pub use rule::FileRule;

use crate::handler::AppErr;
use crate::handler::violation::Localizer;
use crate::http::body::{Body, BodyLimit, BoxError, DEFAULT_BODY_LIMIT, Request};
use crate::http::extract::FromRequest;
use crate::http::header::CONTENT_TYPE;
use crate::http::{HeaderMap, StatusCode};
use bytes::Bytes;
use futures_util::stream;
use http_body_util::BodyExt;
use std::marker::PhantomData;

/// Multipart 解析或读取错误。
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
#[non_exhaustive]
pub struct MultipartError {
    status: StatusCode,
    message: String,
    is_body_error: bool,
}

impl MultipartError {
    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn body_text(&self) -> String {
        self.message.clone()
    }

    fn from_multer(err: multer::Error) -> Self {
        let (status, is_body_error) = match &err {
            multer::Error::FieldSizeExceeded { .. } | multer::Error::StreamSizeExceeded { .. } => {
                (StatusCode::PAYLOAD_TOO_LARGE, true)
            }
            multer::Error::StreamReadFailed(source) => {
                if source.downcast_ref::<BodyLimitReached>().is_some() {
                    (StatusCode::PAYLOAD_TOO_LARGE, true)
                } else {
                    (StatusCode::BAD_REQUEST, true)
                }
            }
            _ => (StatusCode::BAD_REQUEST, false),
        };
        Self {
            status,
            message: err.to_string(),
            is_body_error,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("request body exceeded limit of {0} bytes")]
struct BodyLimitReached(usize);

impl From<MultipartError> for AppErr {
    fn from(error: MultipartError) -> Self {
        let code = if error.is_body_error {
            "invalid_body"
        } else {
            "invalid_multipart"
        };
        AppErr::new(error.status, error.message).with_code(code)
    }
}

/// 单个 multipart 字段的流式读取句柄。
#[derive(Debug)]
pub struct Field<'a> {
    inner: multer::Field<'static>,
    _marker: PhantomData<&'a mut multer::Multipart<'static>>,
}

impl Field<'_> {
    pub fn name(&self) -> Option<&str> {
        self.inner.name()
    }

    pub fn file_name(&self) -> Option<&str> {
        self.inner.file_name()
    }

    pub fn content_type(&self) -> Option<&str> {
        self.inner.content_type().map(|m| m.as_ref())
    }

    pub fn headers(&self) -> &HeaderMap {
        self.inner.headers()
    }

    pub async fn chunk(&mut self) -> Result<Option<Bytes>, MultipartError> {
        self.inner
            .chunk()
            .await
            .map_err(MultipartError::from_multer)
    }

    pub async fn bytes(self) -> Result<Bytes, MultipartError> {
        self.inner
            .bytes()
            .await
            .map_err(MultipartError::from_multer)
    }

    pub async fn text(self) -> Result<String, MultipartError> {
        self.inner.text().await.map_err(MultipartError::from_multer)
    }
}

/// 文件上传请求体。按规则逐个读 part 用 [`Multipart::next_part`]，或用 [`Multipart::next_field`] 自行处理。
/// 缺 boundary 或 `Content-Type` 不是 `multipart/form-data` 时是 400 `invalid_multipart`。
#[derive(Debug)]
pub struct Multipart {
    inner: multer::Multipart<'static>,
    parts: usize,
    localizer: Option<Localizer>,
}

impl Multipart {
    /// 读取下一个原始字段，读完返回 `None`。
    pub async fn next_field(&mut self) -> Result<Option<Field<'_>>, MultipartError> {
        let next = self
            .inner
            .next_field()
            .await
            .map_err(MultipartError::from_multer)?;
        Ok(next.map(|inner| Field {
            inner,
            _marker: PhantomData,
        }))
    }

    /// 取下一个 part 并按 `rule` 里该字段名的规则检查，读完返回 `None`。
    pub async fn next_part(&mut self, rule: &FileRule) -> Result<Option<FormPart<'_>>, AppErr> {
        let Some(inner) = self
            .inner
            .next_field()
            .await
            .map_err(MultipartError::from_multer)?
        else {
            return Ok(None);
        };
        self.parts += 1;
        rule.check_count(self.parts)?;
        let field = Field {
            inner,
            _marker: PhantomData,
        };
        let limits = rule.limits_for(field.name().unwrap_or_default());
        FormPart::read(field, limits, self.localizer.as_ref())
            .await
            .map(Some)
    }
}

fn parse_boundary(headers: &HeaderMap) -> Result<String, AppErr> {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            AppErr::new(
                StatusCode::BAD_REQUEST,
                "Invalid `boundary` for `multipart/form-data` request",
            )
            .with_code("invalid_multipart")
        })?;
    multer::parse_boundary(content_type).map_err(|err| {
        AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_multipart")
    })
}

fn limited_body_stream(
    body: Body,
    limit: usize,
) -> impl futures_util::Stream<Item = Result<Bytes, BoxError>> + Send + 'static {
    stream::unfold(
        (body, 0usize, limit),
        |(mut body, mut read, limit)| async move {
            loop {
                let Some(frame) = body.frame().await else {
                    return None;
                };
                match frame {
                    Ok(frame) => {
                        if let Ok(data) = frame.into_data() {
                            read = read.saturating_add(data.len());
                            if read > limit {
                                let err: BoxError = Box::new(BodyLimitReached(limit));
                                return Some((Err(err), (body, read, limit)));
                            }
                            return Some((Ok(data), (body, read, limit)));
                        }
                    }
                    Err(err) => return Some((Err(err), (body, read, limit))),
                }
            }
        },
    )
}

impl<S: Send + Sync> FromRequest<S> for Multipart {
    type Rejection = AppErr;

    async fn from_request(request: Request, _state: &S) -> Result<Self, AppErr> {
        let localizer = Localizer::of(request.extensions(), request.headers());
        let boundary = parse_boundary(request.headers())?;
        let limit = request
            .extensions()
            .get::<BodyLimit>()
            .map_or(DEFAULT_BODY_LIMIT, |limit| limit.0);
        let stream = limited_body_stream(request.into_body(), limit);
        let inner = multer::Multipart::new(stream, boundary);
        Ok(Self {
            inner,
            parts: 0,
            localizer,
        })
    }
}
