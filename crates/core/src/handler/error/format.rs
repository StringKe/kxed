//! 统一对外业务 API 错误格式化器：一次注册，HTTP REST / JSON-RPC / MCP 三出口共用，
//! 内部传输（Livecell、`/_rpc`、Fabric、HTML 错误页）不受影响，仍走标准 [`ErrorBody`]。

use super::ErrorBody;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

const X_REQUEST_ID: &str = "x-request-id";
const IDEMPOTENCY_OPERATION_ID: &str = "idempotency-operation-id";

/// 触发错误格式化的对外出口类型。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorSurface {
    Http,
    JsonRpc,
    Mcp,
}

/// 挂在请求扩展上的统一操作标识（如幂等层生成的 64 位时间有序 `operation_id`），供错误格式化器零耦合读取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationId(Arc<str>);

impl OperationId {
    pub fn new(id: impl Into<Arc<str>>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 传给 [`ErrorFormatter`] 的只读上下文，包含出口类型、状态码、请求标识、操作标识与请求/响应元信息。
pub struct ErrorFormatCtx<'a> {
    pub surface: ErrorSurface,
    pub status: StatusCode,
    pub request_id: Option<&'a str>,
    pub operation_id: Option<&'a str>,
    pub request_headers: Option<&'a HeaderMap>,
    pub response_headers: Option<&'a HeaderMap>,
    pub request_extensions: Option<&'a Extensions>,
}

/// 统一对外业务 API 错误格式化器（HTTP REST / JSON-RPC / MCP 三出口共用）。
pub trait ErrorFormatter: Send + Sync + 'static {
    /// 渲染核心错误对象（JSON-RPC 放进 `error.data`，MCP 放进 `structuredContent.error`）；
    /// 返回 `None` 时回退框架默认格式。
    fn format_error(&self, body: &ErrorBody, ctx: &ErrorFormatCtx<'_>) -> Option<Value>;

    /// HTTP REST 响应体包装：默认包装为 `{"error": format_error(...)}`；可覆写为任意顶层结构。
    fn format_http(&self, body: &ErrorBody, ctx: &ErrorFormatCtx<'_>) -> Option<Value> {
        self.format_error(body, ctx)
            .map(|error| json!({ "error": error }))
    }

    /// 可选：为 JSON-RPC 2.0 覆写数字错误码；返回 `None` 时沿用框架默认映射。
    fn jsonrpc_code(&self, _body: &ErrorBody, _ctx: &ErrorFormatCtx<'_>) -> Option<i32> {
        None
    }
}

/// 存入 `AppState` 或挂在路由上的共享 [`ErrorFormatter`] 句柄。
#[derive(Clone)]
pub struct SharedErrorFormatter(Arc<dyn ErrorFormatter>);

impl SharedErrorFormatter {
    pub fn new(formatter: impl ErrorFormatter) -> Self {
        Self(Arc::new(formatter))
    }

    pub fn from_arc(formatter: Arc<dyn ErrorFormatter>) -> Self {
        Self(formatter)
    }
}

impl From<Arc<dyn ErrorFormatter>> for SharedErrorFormatter {
    fn from(formatter: Arc<dyn ErrorFormatter>) -> Self {
        Self(formatter)
    }
}

impl Deref for SharedErrorFormatter {
    type Target = dyn ErrorFormatter;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

/// 按统一优先级解析 `operation_id`：`ErrorBody.details["operation_id"]` -> 请求扩展 [`OperationId`] -> `idempotency-operation-id` 响应头。
pub fn resolve_operation_id<'a>(
    body: &'a ErrorBody,
    request_extensions: Option<&'a Extensions>,
    response_headers: Option<&'a HeaderMap>,
) -> Option<&'a str> {
    if let Some(op_id) = body
        .details
        .get("operation_id")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
    {
        return Some(op_id);
    }
    if let Some(op_id) = request_extensions
        .and_then(|ext| ext.get::<OperationId>())
        .map(OperationId::as_str)
        .filter(|s| !s.is_empty())
    {
        return Some(op_id);
    }
    response_headers
        .and_then(|headers| headers.get(IDEMPOTENCY_OPERATION_ID))
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 将 [`SharedErrorFormatter`] 应用到指定 axum `Router`：拦截 4xx/5xx 非 HTML 响应（含 `AppErr`、extractor 与 404/405）。
pub fn apply_http_error_formatter(
    router: axum::Router,
    formatter: SharedErrorFormatter,
) -> axum::Router {
    apply_scoped_http_error_formatter(router, None, formatter)
}

#[derive(Clone)]
struct ScopedErrorFormatter {
    prefix: Option<Arc<str>>,
    formatter: SharedErrorFormatter,
}

/// 将 [`SharedErrorFormatter`] 按可选路径前缀应用到 axum `Router`：
/// 命中 `prefix`（按段边界匹配）或无前缀时拦截 4xx/5xx 非 HTML 响应（含 404/405、认证 401/403 与限流 429）。
pub fn apply_scoped_http_error_formatter(
    router: axum::Router,
    prefix: Option<String>,
    formatter: SharedErrorFormatter,
) -> axum::Router {
    let state = ScopedErrorFormatter {
        prefix: prefix.filter(|p| !p.is_empty()).map(Arc::from),
        formatter,
    };
    router.layer(axum::middleware::from_fn_with_state(
        state,
        format_http_errors,
    ))
}

async fn format_http_errors(
    State(state): State<ScopedErrorFormatter>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(prefix) = state.prefix.as_deref() {
        if !crate::matches_path_prefix(request.uri().path(), prefix) {
            return next.run(request).await;
        }
    }
    let formatter = &state.formatter;
    let is_head = *request.method() == Method::HEAD;
    let request_headers = request.headers().clone();
    let request_op_id = request.extensions().get::<OperationId>().cloned();
    let mut request_ext_snapshot = Extensions::new();
    if let Some(op) = request_op_id {
        request_ext_snapshot.insert(op);
    }
    let response = next.run(request).await;
    let status = response.status();
    if !status.is_client_error() && !status.is_server_error() {
        return response;
    }
    if is_html_response(response.headers()) {
        return response;
    }
    let existing_body = response.extensions().get::<Arc<ErrorBody>>().cloned();
    let body = existing_body.unwrap_or_else(|| Arc::new(synthetic_error_body(status, &response)));
    let header_rid = response
        .headers()
        .get(X_REQUEST_ID)
        .and_then(|v| v.to_str().ok());
    let request_id = body.request_id.as_deref().or(header_rid);
    let operation_id =
        resolve_operation_id(&body, Some(&request_ext_snapshot), Some(response.headers()));
    let ctx = ErrorFormatCtx {
        surface: ErrorSurface::Http,
        status,
        request_id,
        operation_id,
        request_headers: Some(&request_headers),
        response_headers: Some(response.headers()),
        request_extensions: Some(&request_ext_snapshot),
    };
    let Some(rendered) = formatter.format_http(&body, &ctx) else {
        return response;
    };
    let bytes = serde_json::to_vec(&rendered).unwrap_or_else(|_| b"null".to_vec());
    let (mut parts, _old_body) = response.into_parts();
    parts.headers.remove(CONTENT_LENGTH);
    parts
        .headers
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let new_body = if is_head {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    Response::from_parts(parts, new_body)
}

fn synthetic_error_body(status: StatusCode, response: &Response) -> ErrorBody {
    let error = match status {
        StatusCode::NOT_FOUND => "http_not_found",
        StatusCode::METHOD_NOT_ALLOWED => "http_method_not_allowed",
        _ => super::UNCODED,
    };
    let request_id = response
        .headers()
        .get(X_REQUEST_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .or_else(crate::audit::current_request_id);
    ErrorBody {
        error: error.to_owned(),
        message: status.canonical_reason().unwrap_or("error").to_owned(),
        status: status.as_u16(),
        fields: BTreeMap::new(),
        violations: Vec::new(),
        details: BTreeMap::new(),
        retry_after: None,
        failure: None,
        request_id,
    }
}

fn is_html_response(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case("text/html")
        })
}
