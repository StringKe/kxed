//! 声明式请求校验：`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>` 先解析再按 `garde::Validate` 校验，
//! 失败一律返回带 `error` 码的 JSON；字段级错误进 `fields`，带规则 code 与参数的同一份错误进 `violations`。

mod rules;
#[cfg(test)]
mod tests;

use crate::handler::{AppErr, FieldViolation, ValidationMessages};
use crate::RequestContext;
use axum::body::Body;
use axum::extract::rejection::{FormRejection, JsonRejection, QueryRejection};
use axum::extract::{Form, FromRequest, FromRequestParts, Json, Query, Request};
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::sync::Arc;

/// 解析并校验通过的请求数据。
/// ```
/// use kxed_core::Valid;
/// use axum::Json;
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

/// 校验失败时的状态码与 `error` 码。
pub const VALIDATION_FAILED: &str = "validation_failed";

const VALIDATION_MESSAGE: &str = "request validation failed";

/// garde 报告转成 422 `AppErr`，字段文案是 garde 的英文原文；`Valid` 之外自己调用 garde 时使用。
pub fn validation_error(report: &garde::Report) -> AppErr {
    let mut error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, VALIDATION_MESSAGE)
        .with_code(VALIDATION_FAILED);
    for (path, failure) in report.iter() {
        error = error.with_field_error(path.to_string(), failure.message());
    }
    error
}

/// `Valid<..>` 的拒绝：解析失败只带 [`AppErr`]；校验失败另带逐条 [`FieldViolation`]，响应体多一个 `violations` 数组。
/// `?` 经 `From` 转成 `AppErr` 时只保留 `fields`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationRejection {
    error: Box<AppErr>,
    violations: Vec<FieldViolation>,
}

impl ValidationRejection {
    /// 应用自己校验得到的字段错误也用它返回，响应形状与 `Valid` 相同。
    pub fn new(violations: Vec<FieldViolation>) -> Self {
        let mut error = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, VALIDATION_MESSAGE)
            .with_code(VALIDATION_FAILED);
        for violation in &violations {
            error = error.with_field_error(violation.field(), violation.message());
        }
        Self {
            error: Box::new(error),
            violations,
        }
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
        &self.violations
    }
}

impl From<AppErr> for ValidationRejection {
    fn from(error: AppErr) -> Self {
        Self {
            error: Box::new(error),
            violations: Vec::new(),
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
        if self.violations.is_empty() {
            return (*self.error).into_response();
        }
        let mut body = Map::new();
        if let Some(code) = self.error.code() {
            body.insert("error".to_owned(), Value::String(code.to_owned()));
        }
        body.insert("message".to_owned(), Value::String(self.error.to_string()));
        let mut fields = Map::new();
        for violation in &self.violations {
            if let Value::Array(messages) = fields
                .entry(violation.field().to_owned())
                .or_insert_with(|| Value::Array(Vec::new()))
            {
                messages.push(Value::String(violation.message().to_owned()));
            }
        }
        body.insert("fields".to_owned(), Value::Object(fields));
        let violations = self
            .violations
            .iter()
            .map(FieldViolation::to_json)
            .collect();
        body.insert("violations".to_owned(), Value::Array(violations));
        // 状态码、Content-Type 与 `AppErrCode` extension 沿用 AppErr 的响应，只换掉响应体。
        let (parts, _) = (*self.error).into_response().into_parts();
        Response::from_parts(parts, Body::from(Value::Object(body).to_string()))
    }
}

/// 应用装了 [`ValidationMessages`] 时，按本次请求的头改写文案；裸 axum 路由没有 `RequestContext`，保持英文。
struct Localizer {
    messages: Arc<ValidationMessages>,
    headers: HeaderMap,
}

impl Localizer {
    fn of(extensions: &Extensions, headers: &HeaderMap) -> Option<Self> {
        let messages = extensions
            .get::<RequestContext>()?
            .state::<ValidationMessages>()?;
        Some(Self {
            messages,
            headers: negotiation_headers(headers),
        })
    }
}

/// 请求体解析会消费整条请求；只留语言协商要读的两个头，校验通过的请求不必复制整份 HeaderMap。
fn negotiation_headers(headers: &HeaderMap) -> HeaderMap {
    let mut kept = HeaderMap::new();
    for name in [ACCEPT_LANGUAGE, COOKIE] {
        for value in headers.get_all(&name) {
            kept.append(name.clone(), value.clone());
        }
    }
    kept
}

fn check<T>(value: &T, localizer: Option<Localizer>) -> Result<(), ValidationRejection>
where
    T: garde::Validate,
    T::Context: Default,
{
    rules::violations(value, &T::Context::default()).map_err(|mut violations| {
        if let Some(localizer) = localizer {
            localizer
                .messages
                .rewrite(&localizer.headers, &mut violations);
        }
        ValidationRejection::new(violations)
    })
}

fn json_rejection(rejection: JsonRejection) -> AppErr {
    match rejection {
        JsonRejection::MissingJsonContentType(_) => unsupported_media_type(rejection.body_text()),
        JsonRejection::JsonDataError(_) | JsonRejection::JsonSyntaxError(_) => {
            AppErr::new(StatusCode::BAD_REQUEST, rejection.body_text()).with_code("invalid_json")
        }
        other => invalid_body(other.status(), other.body_text()),
    }
}

fn form_rejection(rejection: FormRejection) -> AppErr {
    match rejection {
        FormRejection::InvalidFormContentType(_) => unsupported_media_type(rejection.body_text()),
        FormRejection::FailedToDeserializeForm(_)
        | FormRejection::FailedToDeserializeFormBody(_) => {
            AppErr::new(StatusCode::BAD_REQUEST, rejection.body_text()).with_code("invalid_form")
        }
        other => invalid_body(other.status(), other.body_text()),
    }
}

fn invalid_body(status: StatusCode, message: String) -> AppErr {
    AppErr::new(status, message).with_code("invalid_body")
}

fn query_rejection(rejection: QueryRejection) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, rejection.body_text()).with_code("invalid_query")
}

fn unsupported_media_type(message: String) -> AppErr {
    AppErr::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, message).with_code("unsupported_media_type")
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
        let Json(value) = Json::<T>::from_request(request, state)
            .await
            .map_err(json_rejection)?;
        check(&value, localizer)?;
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
        let Form(value) = Form::<T>::from_request(request, state)
            .await
            .map_err(form_rejection)?;
        check(&value, localizer)?;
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
        let Query(value) = Query::<T>::from_request_parts(parts, state)
            .await
            .map_err(query_rejection)?;
        check(&value, Localizer::of(&parts.extensions, &parts.headers))?;
        Ok(Self(Query(value)))
    }
}
