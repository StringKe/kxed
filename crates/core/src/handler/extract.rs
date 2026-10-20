//! handler 的 `Json`、`Query`、`Form`、`Path`（与 `multipart` 模块的 `Multipart`）：解析失败与 `Valid<..>` 一样返回带 `error` 码的 JSON `AppErr`，
//! 客户端按同一个 `error` 字段分支，不必区分 axum 原生的 text/plain 拒绝。

use crate::handler::AppErr;
use axum::extract::rejection::{FormRejection, JsonRejection, PathRejection, QueryRejection};
use axum::extract::{
    FromRequest, FromRequestParts, OptionalFromRequest, OptionalFromRequestParts, Request,
};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde::Serialize;

macro_rules! extractor {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
        pub struct $name<T>(pub T);

        impl<T> std::ops::Deref for $name<T> {
            type Target = T;

            fn deref(&self) -> &T {
                &self.0
            }
        }

        impl<T> std::ops::DerefMut for $name<T> {
            fn deref_mut(&mut self) -> &mut T {
                &mut self.0
            }
        }

        impl<T> From<T> for $name<T> {
            fn from(value: T) -> Self {
                Self(value)
            }
        }
    };
}

extractor!(
    /// JSON 请求体与响应体。类型不符或语法错误是 400 `invalid_json`，缺 `Content-Type: application/json` 是 415 `unsupported_media_type`。
    Json
);
extractor!(
    /// URL 查询参数；解析失败是 400 `invalid_query`。
    Query
);
extractor!(
    /// 表单请求体与响应体；解析失败是 400 `invalid_form`，Content-Type 不符是 415 `unsupported_media_type`。
    Form
);
extractor!(
    /// 路径参数；解析失败是 400 `invalid_path`，路由模板与类型不符是 500。
    Path
);

impl<T, S> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppErr> {
        let json = <axum::Json<T> as FromRequest<S>>::from_request(request, state).await;
        Ok(Self(json.map_err(json_rejection)?.0))
    }
}

/// `Option<Json<T>>`：没有 `Content-Type` 时是 `None`，与 axum 相同。
impl<T, S> OptionalFromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Option<Self>, AppErr> {
        let json = <axum::Json<T> as OptionalFromRequest<S>>::from_request(request, state).await;
        Ok(json.map_err(json_rejection)?.map(|json| Self(json.0)))
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

impl<T, S> FromRequest<S> for Form<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Self, AppErr> {
        let form = <axum::Form<T> as FromRequest<S>>::from_request(request, state).await;
        Ok(Self(form.map_err(form_rejection)?.0))
    }
}

impl<T: Serialize> IntoResponse for Form<T> {
    fn into_response(self) -> Response {
        axum::Form(self.0).into_response()
    }
}

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppErr> {
        let query =
            <axum::extract::Query<T> as FromRequestParts<S>>::from_request_parts(parts, state)
                .await;
        Ok(Self(query.map_err(query_rejection)?.0))
    }
}

impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppErr> {
        let path =
            <axum::extract::Path<T> as FromRequestParts<S>>::from_request_parts(parts, state).await;
        Ok(Self(path.map_err(path_rejection)?.0))
    }
}

/// `Option<Path<T>>`：路由没有路径参数时是 `None`，与 axum 相同。
impl<T, S> OptionalFromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send + 'static,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Option<Self>, AppErr> {
        let path = <axum::extract::Path<T> as OptionalFromRequestParts<S>>::from_request_parts(
            parts, state,
        )
        .await;
        Ok(path.map_err(path_rejection)?.map(|path| Self(path.0)))
    }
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

fn query_rejection(rejection: QueryRejection) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, rejection.body_text()).with_code("invalid_query")
}

fn path_rejection(rejection: PathRejection) -> AppErr {
    rejected(rejection.status(), rejection.body_text(), "invalid_path")
}

fn invalid_body(status: StatusCode, message: String) -> AppErr {
    rejected(status, message, "invalid_body")
}

/// 5xx 是路由模板与提取类型不符（如 `MissingPathParams`）这类服务端缺陷：原文带 Rust 类型名，只进 error 日志，
/// 响应体与其余 5xx 一样固定，code 照留便于定位；重试同一路由仍然不符，所以是 `AppErr::wiring`。
#[track_caller]
pub(super) fn rejected(status: StatusCode, message: String, code: &'static str) -> AppErr {
    if status.is_server_error() {
        AppErr::wiring(message).with_code(code)
    } else {
        AppErr::new(status, message).with_code(code)
    }
}

fn unsupported_media_type(message: String) -> AppErr {
    AppErr::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, message).with_code("unsupported_media_type")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallFailure, FailureClass};

    #[test]
    fn a_server_side_rejection_is_settled_and_not_executed() {
        let wiring = rejected(
            StatusCode::INTERNAL_SERVER_ERROR,
            "missing path params".to_owned(),
            "invalid_path",
        );
        assert_eq!(wiring.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(wiring.class(), FailureClass::Settled);
        assert!(!wiring.may_have_executed());
        assert_eq!(CallFailure::code(&wiring), "invalid_path");
    }
}
