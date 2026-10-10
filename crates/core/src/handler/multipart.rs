//! `Multipart` 与其余 kxed extractor 同一种拒绝形状：请求不是合法的 multipart 时返回带 `error` 码的 JSON，
//! 读字段的 `MultipartError` 经 `?` 转成同样的 `AppErr`。

use crate::handler::extract::rejected;
use crate::handler::AppErr;
use axum::extract::multipart::MultipartError;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;

/// 文件上传请求体，用法与 axum 的 `Multipart` 相同（`next_field`、`chunk`）。缺 boundary 或 `Content-Type`
/// 不是 `multipart/form-data` 时是 400 `invalid_multipart`。
#[derive(Debug)]
pub struct Multipart(pub axum::extract::Multipart);

impl std::ops::Deref for Multipart {
    type Target = axum::extract::Multipart;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Multipart {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<S> FromRequest<S> for Multipart
where
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppErr> {
        match axum::extract::Multipart::from_request(request, state).await {
            Ok(multipart) => Ok(Self(multipart)),
            Err(rejection) => Err(rejected(
                rejection.status(),
                rejection.body_text(),
                "invalid_multipart",
            )),
        }
    }
}

/// 读请求体失败与 `Json`、`Form` 同一结局：超过上限是 413、其余（axum 记成 500 的中途断连）是 400，code 都是 `invalid_body`；
/// 格式错误是 400 `invalid_multipart`。
impl From<MultipartError> for AppErr {
    fn from(error: MultipartError) -> Self {
        let status = error.status();
        let message = error.body_text();
        if status == StatusCode::PAYLOAD_TOO_LARGE {
            AppErr::new(status, message).with_code("invalid_body")
        } else if status.is_server_error() {
            AppErr::new(StatusCode::BAD_REQUEST, message).with_code("invalid_body")
        } else {
            AppErr::new(status, message).with_code("invalid_multipart")
        }
    }
}
