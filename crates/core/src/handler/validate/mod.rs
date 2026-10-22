//! 声明式请求校验：`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>` 先解析再按 `garde::Validate` 校验，
//! 失败一律返回带 `error` 码的 JSON；字段级错误进 `fields`，带规则 code 与参数的同一份错误进 `violations`。

mod rules;
#[cfg(test)]
mod tests;

use crate::handler::violation::{validation_failed, Localizer};
use crate::handler::{AppErr, FieldViolation, Form, Json, Query, ValidationMessages};
use crate::AppCtx;
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;

const PRECOGNITION: HeaderName = HeaderName::from_static("precognition");
const PRECOGNITION_SUCCESS: HeaderName = HeaderName::from_static("precognition-success");

fn precognitive(headers: &HeaderMap) -> bool {
    headers
        .get(PRECOGNITION)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"true"))
}

/// 解析并校验通过的请求数据。
/// ```
/// use kxed_core::{Json, Valid};
///
/// #[derive(serde::Deserialize, garde::Validate)]
/// struct Signup {
///     #[garde(length(min = 3, max = 32))]
///     username: String,
/// }
///
/// async fn signup(Valid(Json(body)): Valid<Json<Signup>>) -> String {
///     body.username
/// }
/// # let _ = axum::Router::<()>::new().route("/", axum::routing::post(signup));
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct Valid<E>(pub E);

/// garde 报告转成 422 `AppErr`，字段文案是 garde 的英文原文，`violations` 的规则 code 是 `custom`；`Valid` 之外自己调用 garde 时使用。
pub fn validation_error(report: &garde::Report) -> AppErr {
    let violations = report
        .iter()
        .map(|(path, failure)| rules::decode(path.to_string(), failure.message()))
        .collect();
    validation_failed(violations)
}

/// 请求带 `Precognition: true` 时校验通过也以拒绝返回：204 加 `Precognition-Success: true`，handler 不执行；校验失败仍是 422。
/// `Valid<..>` 的拒绝：解析失败只带 [`AppErr`]；校验失败另带逐条 [`FieldViolation`]，响应体多一个 `violations` 数组。
/// `?` 经 `From` 转成 `AppErr` 时两者都保留。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationRejection {
    error: Box<AppErr>,
    precognition_passed: bool,
}

impl ValidationRejection {
    /// 应用自己校验得到的字段错误也用它返回，响应形状与 `Valid` 相同，文案原样发出。
    pub fn new(violations: impl IntoIterator<Item = FieldViolation>) -> Self {
        Self {
            error: Box::new(validation_failed(violations.into_iter().collect())),
            precognition_passed: false,
        }
    }

    /// handler 自己判定的字段错误（如邮箱已被占用）按本次请求的语言改写文案，Fluent key 与 `Valid` 相同（`validation-<rule>`）；
    /// 没装 `I18nPlugin` 时保留传入的文案。收请求头而不是 `RequestLanguage`：kxed-core 不依赖 i18n plugin。
    pub fn new_localized(
        ctx: &AppCtx,
        headers: &HeaderMap,
        violations: impl IntoIterator<Item = FieldViolation>,
    ) -> Self {
        let mut violations: Vec<FieldViolation> = violations.into_iter().collect();
        if let Some(messages) = ctx.state::<ValidationMessages>() {
            Localizer::new(messages, headers).rewrite(&mut violations);
        }
        Self::new(violations)
    }

    pub fn status(&self) -> StatusCode {
        self.error.status()
    }

    pub fn code(&self) -> Option<&str> {
        self.error.code()
    }

    pub fn app_err(&self) -> &AppErr {
        &self.error
    }

    pub fn violations(&self) -> &[FieldViolation] {
        self.error.violations()
    }
}

impl ValidationRejection {
    fn precognition_passed() -> Self {
        Self {
            error: Box::new(AppErr::new(StatusCode::NO_CONTENT, "")),
            precognition_passed: true,
        }
    }
}

impl From<AppErr> for ValidationRejection {
    fn from(error: AppErr) -> Self {
        Self {
            error: Box::new(error),
            precognition_passed: false,
        }
    }
}

impl From<ValidationRejection> for AppErr {
    fn from(rejection: ValidationRejection) -> Self {
        *rejection.error
    }
}

impl std::fmt::Display for ValidationRejection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.error, formatter)
    }
}

impl std::error::Error for ValidationRejection {}

impl IntoResponse for ValidationRejection {
    fn into_response(self) -> Response {
        if self.precognition_passed {
            return (StatusCode::NO_CONTENT, [(PRECOGNITION_SUCCESS, "true")]).into_response();
        }
        (*self.error).into_response()
    }
}

fn check<T>(
    value: &T,
    localizer: Option<Localizer>,
    precognitive: bool,
) -> Result<(), ValidationRejection>
where
    T: garde::Validate,
    T::Context: Default,
{
    rules::violations(value, &T::Context::default())
        .map_err(|mut violations| {
            if let Some(localizer) = localizer {
                localizer.rewrite(&mut violations);
            }
            ValidationRejection::new(violations)
        })
        .and_then(|()| {
            if precognitive {
                Err(ValidationRejection::precognition_passed())
            } else {
                Ok(())
            }
        })
}

impl<T, S> FromRequest<S> for Valid<Json<T>>
where
    T: DeserializeOwned + garde::Validate,
    T::Context: Default,
    S: Send + Sync,
{
    type Rejection = ValidationRejection;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let localizer = Localizer::of(request.extensions(), request.headers());
        let precognitive = precognitive(request.headers());
        let Json(value) = Json::<T>::from_request(request, state).await?;
        check(&value, localizer, precognitive)?;
        Ok(Self(Json(value)))
    }
}

impl<T, S> FromRequest<S> for Valid<Form<T>>
where
    T: DeserializeOwned + garde::Validate,
    T::Context: Default,
    S: Send + Sync,
{
    type Rejection = ValidationRejection;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let localizer = Localizer::of(request.extensions(), request.headers());
        let precognitive = precognitive(request.headers());
        let Form(value) = Form::<T>::from_request(request, state).await?;
        check(&value, localizer, precognitive)?;
        Ok(Self(Form(value)))
    }
}

impl<T, S> FromRequestParts<S> for Valid<Query<T>>
where
    T: DeserializeOwned + garde::Validate,
    T::Context: Default,
    S: Send + Sync,
{
    type Rejection = ValidationRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Query(value) = Query::<T>::from_request_parts(parts, state).await?;
        check(
            &value,
            Localizer::of(&parts.extensions, &parts.headers),
            precognitive(&parts.headers),
        )?;
        Ok(Self(Query(value)))
    }
}
