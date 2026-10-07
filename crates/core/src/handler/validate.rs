//! 声明式请求校验：`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>` 先解析再按 `garde::Validate` 校验，
//! 失败一律返回带 `error` 码的 `AppErr`，字段级错误进 `fields`。

use crate::handler::AppErr;
use axum::extract::rejection::{FormRejection, JsonRejection, QueryRejection};
use axum::extract::{Form, FromRequest, FromRequestParts, Json, Query, Request};
use axum::http::request::Parts;
use axum::http::StatusCode;
use serde::de::DeserializeOwned;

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

pub fn validation_error(report: &garde::Report) -> AppErr {
    let mut error = AppErr::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "request validation failed",
    )
    .with_code(VALIDATION_FAILED);
    for (path, failure) in report.iter() {
        error = error.with_field_error(path.to_string(), failure.message());
    }
    error
}

fn check<T>(value: &T) -> Result<(), AppErr>
where
    T: garde::Validate,
    T::Context: Default,
{
    value
        .validate_with(&T::Context::default())
        .map_err(|report| validation_error(&report))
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
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(request, state)
            .await
            .map_err(json_rejection)?;
        check(&value)?;
        Ok(Self(Json(value)))
    }
}

impl<T, S> FromRequest<S> for Valid<Form<T>>
where
    T: DeserializeOwned + garde::Validate,
    T::Context: Default,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Form(value) = Form::<T>::from_request(request, state)
            .await
            .map_err(form_rejection)?;
        check(&value)?;
        Ok(Self(Form(value)))
    }
}

impl<T, S> FromRequestParts<S> for Valid<Query<T>>
where
    T: DeserializeOwned + garde::Validate,
    T::Context: Default,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Query(value) = Query::<T>::from_request_parts(parts, state)
            .await
            .map_err(query_rejection)?;
        check(&value)?;
        Ok(Self(Query(value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::response::IntoResponse;

    #[derive(Debug, serde::Deserialize, garde::Validate)]
    struct Signup {
        #[garde(length(min = 3))]
        username: String,
    }

    fn request(content_type: Option<&str>, body: &'static str) -> Request {
        let mut builder = Request::builder().method("POST").uri("/?username=ab");
        if let Some(content_type) = content_type {
            builder = builder.header("content-type", content_type);
        }
        builder.body(Body::from(body)).unwrap()
    }

    async fn json(content_type: Option<&str>, body: &'static str) -> Result<String, AppErr> {
        Valid::<Json<Signup>>::from_request(request(content_type, body), &())
            .await
            .map(|Valid(Json(signup))| signup.username)
    }

    #[tokio::test]
    async fn json_maps_parse_media_type_and_validation_failures() {
        assert_eq!(
            json(Some("application/json"), r#"{"username":"alice"}"#)
                .await
                .unwrap(),
            "alice"
        );
        let syntax = json(Some("application/json"), "{").await.unwrap_err();
        assert_eq!(
            (syntax.status(), syntax.code()),
            (StatusCode::BAD_REQUEST, Some("invalid_json"))
        );
        let media = json(None, r#"{"username":"alice"}"#).await.unwrap_err();
        assert_eq!(
            (media.status(), media.code()),
            (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                Some("unsupported_media_type")
            )
        );
        let invalid = json(Some("application/json"), r#"{"username":"al"}"#)
            .await
            .unwrap_err();
        assert_eq!(
            (invalid.status(), invalid.code()),
            (StatusCode::UNPROCESSABLE_ENTITY, Some(VALIDATION_FAILED))
        );
        assert_eq!(invalid.field_errors()[0].0, "username");
        let body = to_bytes(invalid.into_response().into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(body["fields"]["username"][0].is_string(), "{body}");
    }

    #[tokio::test]
    async fn form_and_query_validate_after_parsing() {
        let form = Valid::<Form<Signup>>::from_request(
            request(Some("application/x-www-form-urlencoded"), "username=al"),
            &(),
        )
        .await
        .unwrap_err();
        assert_eq!(form.code(), Some(VALIDATION_FAILED));
        let (mut parts, _) = request(None, "").into_parts();
        let query = Valid::<Query<Signup>>::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
        assert_eq!(query.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn every_parse_failure_carries_a_code() {
        let form = Valid::<Form<Signup>>::from_request(request(None, "username=alice"), &())
            .await
            .unwrap_err();
        assert_eq!(
            (form.status(), form.code()),
            (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                Some("unsupported_media_type")
            )
        );
        let (mut parts, _) = Request::builder()
            .uri("/?name=alice")
            .body(Body::empty())
            .unwrap()
            .into_parts();
        let query = Valid::<Query<Signup>>::from_request_parts(&mut parts, &())
            .await
            .unwrap_err();
        assert_eq!(
            (query.status(), query.code()),
            (StatusCode::BAD_REQUEST, Some("invalid_query"))
        );
        let oversized = Request::builder()
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(vec![b' '; 2 * 1024 * 1024 + 1]))
            .unwrap();
        let body = Valid::<Json<Signup>>::from_request(oversized, &())
            .await
            .unwrap_err();
        assert_eq!(
            (body.status(), body.code()),
            (StatusCode::PAYLOAD_TOO_LARGE, Some("invalid_body"))
        );
    }
}
