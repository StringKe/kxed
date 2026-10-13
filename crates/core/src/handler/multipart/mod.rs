//! `Multipart` 与其余 kxed extractor 同一种拒绝形状：请求不是合法的 multipart 时返回带 `error` 码的 JSON，
//! 读字段的 `MultipartError` 经 `?` 转成同样的 `AppErr`。`next_file` 按 [`FileRule`] 限制大小、个数与类型。

mod file;
mod rule;
#[cfg(test)]
mod tests;

pub use file::UploadedFile;
pub use rule::FileRule;

use crate::handler::extract::rejected;
use crate::handler::AppErr;
use axum::extract::multipart::MultipartError;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;

/// 文件上传请求体。按规则逐个读文件用 [`Multipart::next_file`]；也可经 `Deref` 用 axum 的 `next_field`、`chunk` 自己处理。
/// 缺 boundary 或 `Content-Type` 不是 `multipart/form-data` 时是 400 `invalid_multipart`。
#[derive(Debug)]
pub struct Multipart {
    inner: axum::extract::Multipart,
    parts: usize,
}

impl Multipart {
    /// 取下一个 part 并按 `rule` 检查，读完返回 `None`。类型按内容前缀判定，不信 part 自报的 `Content-Type`；
    /// 没有 `filename` 的文本字段照样返回（`file_name()` 为 `None`），只受大小与个数限制。
    /// 个数超限是 413 `too_many_fields`，类型不在白名单是 422 `validation_failed`，大小超限在读到超出的那一块时返回 413 `file_too_large`。
    /// ```
    /// use kxed_core::{AppErr, FileRule, Multipart};
    ///
    /// async fn avatar(mut form: Multipart) -> Result<String, AppErr> {
    ///     let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    ///     let mut stored = Vec::new();
    ///     while let Some(file) = form.next_file(&rule).await? {
    ///         let mime = file.mime();
    ///         let bytes = file.bytes().await?;
    ///         stored.push(format!("{mime} {}", bytes.len()));
    ///     }
    ///     Ok(stored.join(","))
    /// }
    /// # let _ = axum::Router::<()>::new().route("/", axum::routing::post(avatar));
    /// ```
    pub async fn next_file(&mut self, rule: &FileRule) -> Result<Option<UploadedFile<'_>>, AppErr> {
        let Some(field) = self.inner.next_field().await? else {
            return Ok(None);
        };
        self.parts += 1;
        rule.check_count(self.parts)?;
        UploadedFile::sniff(field, rule).await.map(Some)
    }
}

impl std::ops::Deref for Multipart {
    type Target = axum::extract::Multipart;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl std::ops::DerefMut for Multipart {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl<S> FromRequest<S> for Multipart
where
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppErr> {
        match axum::extract::Multipart::from_request(request, state).await {
            Ok(inner) => Ok(Self { inner, parts: 0 }),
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
