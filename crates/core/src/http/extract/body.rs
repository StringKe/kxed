//! 读取请求体的提取器：`Bytes`、`String`、`Json<T>`、`Form<T>`，统一尊重 [`BodyLimit`]。

use super::{FromRequest, OptionalFromRequest};
use crate::handler::AppErr;
use crate::http::body::{Body, BodyLimit, DEFAULT_BODY_LIMIT, Request};
use crate::http::response::{IntoResponse, Response, mark_construction_failure};
use bytes::Bytes;
use http::header::{CONTENT_TYPE, HeaderValue};
use http::{HeaderMap, Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::ops::{Deref, DerefMut};

pub(crate) fn body_limit_of(req: &Request) -> usize {
    req.extensions()
        .get::<BodyLimit>()
        .map_or(DEFAULT_BODY_LIMIT, |limit| limit.0)
}

impl<S: Send + Sync> FromRequest<S> for Bytes {
    type Rejection = AppErr;

    async fn from_request(req: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let limit = body_limit_of(&req);
        req.into_body()
            .collect_limited(limit)
            .await
            .map_err(|err| err.into_app_err())
    }
}

impl<S: Send + Sync> FromRequest<S> for String {
    type Rejection = AppErr;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state).await?;
        String::from_utf8(bytes.to_vec()).map_err(|err| {
            AppErr::new(
                StatusCode::BAD_REQUEST,
                format!("invalid UTF-8 body: {err}"),
            )
            .with_code("invalid_body")
        })
    }
}

/// JSON 请求体与响应体：强制校验 `Content-Type: application/json`，不匹配返回 415。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Json<T>(pub T);

impl<T> Deref for Json<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Json<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> From<T> for Json<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Ok(parsed) = value.parse::<mime::Mime>() else {
        return false;
    };
    parsed.type_() == "application"
        && (parsed.subtype() == "json" || parsed.suffix().is_some_and(|s| s == "json"))
}

fn parse_json_bytes<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, AppErr> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = serde_path_to_error::deserialize(&mut de).map_err(|err| {
        AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_json")
    })?;
    de.end().map_err(|err| {
        AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_json")
    })?;
    Ok(value)
}

impl<T, S> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        if !is_json_content_type(req.headers()) {
            return Err(AppErr::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected request with `Content-Type: application/json`",
            )
            .with_code("unsupported_media_type"));
        }
        let bytes = Bytes::from_request(req, state).await?;
        Ok(Self(parse_json_bytes(&bytes)?))
    }
}

impl<T, S> OptionalFromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(req: Request, state: &S) -> Result<Option<Self>, Self::Rejection> {
        if !req.headers().contains_key(CONTENT_TYPE) {
            return Ok(None);
        }
        <Json<T> as FromRequest<S>>::from_request(req, state)
            .await
            .map(Some)
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        match serde_json::to_vec(&self.0) {
            Ok(bytes) => {
                let mut res = Response::new(Body::from(bytes));
                res.headers_mut()
                    .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                res
            }
            Err(err) => mark_construction_failure(
                AppErr::internal(format!("failed to serialize JSON response: {err}"))
                    .into_response(),
            ),
        }
    }
}

/// 表单请求体与响应体（`application/x-www-form-urlencoded`）；GET/HEAD 从查询串解析。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Form<T>(pub T);

impl<T> Deref for Form<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Form<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<T> From<T> for Form<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

fn is_form_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Ok(parsed) = value.parse::<mime::Mime>() else {
        return false;
    };
    parsed.type_() == "application" && parsed.subtype() == "x-www-form-urlencoded"
}

impl<T, S> FromRequest<S> for Form<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        if matches!(*req.method(), Method::GET | Method::HEAD) {
            let query = req.uri().query().unwrap_or_default();
            let value = serde_urlencoded::from_str(query).map_err(|err| {
                AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_form")
            })?;
            return Ok(Self(value));
        }
        if !is_form_content_type(req.headers()) {
            return Err(AppErr::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected request with `Content-Type: application/x-www-form-urlencoded`",
            )
            .with_code("unsupported_media_type"));
        }
        let bytes = Bytes::from_request(req, state).await?;
        let value = serde_urlencoded::from_bytes(&bytes).map_err(|err| {
            AppErr::new(StatusCode::BAD_REQUEST, err.to_string()).with_code("invalid_form")
        })?;
        Ok(Self(value))
    }
}

impl<T: Serialize> IntoResponse for Form<T> {
    fn into_response(self) -> Response {
        match serde_urlencoded::to_string(&self.0) {
            Ok(encoded) => {
                let mut res = Response::new(Body::from(encoded));
                res.headers_mut().insert(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/x-www-form-urlencoded"),
                );
                res
            }
            Err(err) => mark_construction_failure(
                AppErr::internal(format!("failed to serialize form response: {err}"))
                    .into_response(),
            ),
        }
    }
}
