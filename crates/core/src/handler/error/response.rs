use super::{AppErr, ErrorBody};
use crate::http::body::Body;
use crate::http::header::{CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use crate::http::response::{IntoResponse, Response};
use crate::http::{HeaderValue, StatusCode};
use serde_json::Value;
use std::borrow::Cow;
use std::sync::Arc;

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
    fn into_response(mut self) -> Response {
        // 过载与关闭中的 503 是暂时状态，未显式设置时给客户端一个最小退避，避免立即重试放大过载。
        if self.retry_after_secs.is_none() && self.status == StatusCode::SERVICE_UNAVAILABLE {
            self.retry_after_secs = Some(1);
        }
        let code = self.code.clone().map(AppErrCode);
        let origin = self.origin();
        let structured = Arc::new(build_error_body(&self));
        let json_text =
            serde_json::to_string(structured.as_ref()).unwrap_or_else(|_| "null".into());
        let mut response = Response::new(Body::from(json_text));
        *response.status_mut() = self.status;
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        // RFC 9110 要求 401 带 challenge；框架各条认证路径与业务 401 都从这里统一补上。
        if self.status == StatusCode::UNAUTHORIZED {
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static(BEARER_CHALLENGE));
        }
        if let Some(secs) = self.retry_after_secs {
            headers.insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        response.extensions_mut().insert(structured);
        if let Some(code) = code {
            response.extensions_mut().insert(code);
        }
        if let Some(origin) = origin {
            response.extensions_mut().insert(origin);
        }
        response
    }
}

fn build_error_body(error: &AppErr) -> ErrorBody {
    let mut body = error.body();
    if body.request_id.is_none() {
        body.request_id = crate::audit::current_request_id();
    }
    body
}

#[doc(hidden)]
pub fn error_body(error: &AppErr) -> Value {
    serde_json::to_value(build_error_body(error)).unwrap_or(Value::Null)
}
