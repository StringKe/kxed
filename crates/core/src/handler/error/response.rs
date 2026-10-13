use super::{is_reserved_key, AppErr};
use crate::handler::FieldViolation;
use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::borrow::Cow;

const BEARER_CHALLENGE: &str = "Bearer realm=\"kxed\"";

/// `AppErr` 转成响应时附在 response extensions 上的错误码，供 host 与中间件写日志时读取，不必解析响应体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppErrCode(Cow<'static, str>);

impl AppErrCode {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl IntoResponse for AppErr {
    fn into_response(self) -> Response {
        // 过载与关闭中的 503 是暂时状态，未显式设置时给客户端一个最小退避，避免立即重试放大过载。
        let retry_after = self
            .retry_after_secs
            .or((self.status == StatusCode::SERVICE_UNAVAILABLE).then_some(1));
        let code = self.code.clone().map(AppErrCode);
        let origin = self.origin();
        let mut response =
            if self.code.is_none() && self.details.is_empty() && self.fields.is_none() {
                (self.status, self.message).into_response()
            } else {
                json_response(self)
            };
        // RFC 9110 要求 401 带 challenge；框架各条认证路径与业务 401 都从这里统一补上。
        if response.status() == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static(BEARER_CHALLENGE));
        }
        if let Some(secs) = retry_after {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        if let Some(code) = code {
            response.extensions_mut().insert(code);
        }
        if let Some(origin) = origin {
            response.extensions_mut().insert(origin);
        }
        response
    }
}

fn json_response(error: AppErr) -> Response {
    let mut body = Map::new();
    if let Some(code) = error.code {
        body.insert("error".to_owned(), Value::String(code.into_owned()));
    }
    body.insert("message".to_owned(), Value::String(error.message));
    for (key, value) in error.details {
        if !is_reserved_key(&key) {
            body.insert(key.into_owned(), Value::String(value));
        }
    }
    if let Some(errors) = error.fields {
        let mut fields = Map::new();
        for (field, message) in errors.fields {
            if let Value::Array(messages) = fields
                .entry(field)
                .or_insert_with(|| Value::Array(Vec::new()))
            {
                messages.push(Value::String(message));
            }
        }
        body.insert("fields".to_owned(), Value::Object(fields));
        if !errors.violations.is_empty() {
            let violations = errors
                .violations
                .iter()
                .map(FieldViolation::to_json)
                .collect();
            body.insert("violations".to_owned(), Value::Array(violations));
        }
    }
    let mut response = Response::new(Body::from(Value::Object(body).to_string()));
    *response.status_mut() = error.status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}
