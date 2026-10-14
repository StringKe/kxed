//! `Multipart` 与其余 kxed extractor 同一种拒绝形状：请求不是合法的 multipart 时返回带 `error` 码的 JSON，
//! 读字段的 `MultipartError` 经 `?` 转成同样的 `AppErr`。`next_part` 按 [`FileRule`] 限制大小、个数与类型。

#[cfg(test)]
mod field_tests;
mod file;
mod rule;
#[cfg(test)]
mod tests;

pub use file::{detect_mime, FilePart, FormPart};
pub use rule::FileRule;

use crate::handler::extract::rejected;
use crate::handler::violation::Localizer;
use crate::handler::AppErr;
use axum::extract::multipart::MultipartError;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;

/// 文件上传请求体。按规则逐个读 part 用 [`Multipart::next_part`]；也可经 `Deref` 用 axum 的 `next_field`、`chunk` 自己处理。
/// 缺 boundary 或 `Content-Type` 不是 `multipart/form-data` 时是 400 `invalid_multipart`。
#[derive(Debug)]
pub struct Multipart {
    inner: axum::extract::Multipart,
    parts: usize,
    localizer: Option<Localizer>,
}

impl Multipart {
    /// 取下一个 part 并按 `rule` 里该字段名的规则检查，读完返回 `None`。带 `filename` 的是 [`FormPart::File`]，类型按内容判定；
    /// 其余是 [`FormPart::Text`]，值须为 UTF-8。个数超限是 413 `too_many_fields`，类型不在白名单是 422 `validation_failed`
    /// （`violations` 规则 code `file_type`），大小超限在读到超出的那一块时返回 413 `file_too_large`。
    /// ```
    /// use kxed_core::{AppErr, FileRule, FormPart, Multipart};
    ///
    /// async fn avatar(mut form: Multipart) -> Result<String, AppErr> {
    ///     let rule = FileRule::new()
    ///         .max_bytes(4 << 10)
    ///         .max_fields(3)
    ///         .field("avatar", FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]));
    ///     let mut stored = Vec::new();
    ///     while let Some(part) = form.next_part(&rule).await? {
    ///         match part {
    ///             FormPart::Text { name, value } => stored.push(format!("{name}={value}")),
    ///             FormPart::File(file) => {
    ///                 let mime = file.mime();
    ///                 let bytes = file.bytes().await?;
    ///                 stored.push(format!("{mime} {}", bytes.len()));
    ///             }
    ///         }
    ///     }
    ///     Ok(stored.join(","))
    /// }
    /// # let _ = axum::Router::<()>::new().route("/", axum::routing::post(avatar));
    /// ```
    pub async fn next_part(&mut self, rule: &FileRule) -> Result<Option<FormPart<'_>>, AppErr> {
        let Some(field) = self.inner.next_field().await? else {
            return Ok(None);
        };
        self.parts += 1;
        rule.check_count(self.parts)?;
        let limits = rule.limits_for(field.name().unwrap_or_default());
        FormPart::read(field, limits, self.localizer.as_ref())
            .await
            .map(Some)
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
        let localizer = Localizer::of(request.extensions(), request.headers());
        match axum::extract::Multipart::from_request(request, state).await {
            Ok(inner) => Ok(Self {
                inner,
                parts: 0,
                localizer,
            }),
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
