use super::{is_reserved_key, AppErr};
use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, RETRY_AFTER};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};

impl IntoResponse for AppErr {
    fn into_response(self) -> Response {
        // 过载与关闭中的 503 是暂时状态，未显式设置时给客户端一个最小退避，避免立即重试放大过载。
        let retry_after = self
            .retry_after_secs
            .or((self.status == StatusCode::SERVICE_UNAVAILABLE).then_some(1));
        let mut response = if self.code.is_none() && self.details.is_empty() {
            (self.status, self.message).into_response()
        } else {
            json_response(self)
        };
        if let Some(secs) = retry_after {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(secs));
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
    let mut response = Response::new(Body::from(Value::Object(body).to_string()));
    *response.status_mut() = error.status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}
