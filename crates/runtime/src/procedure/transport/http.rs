//! `POST /_rpc/{name}`：JSON 进，结果或元素流出。检查都在 `execute` 里，这里只做传输层的事：内容类型、CSRF、版本头、名字查找与流的帧编码。

use super::config::RpcConfig;
use super::stream::sse;
use crate::procedure::registry::find_visible;
use crate::procedure::{
    CallMeta, CallRequest, Capabilities, Origin, ProcedureKind, ProcedureLayers,
    ProcedureRegistration, Session, WireOutput, CONFIRMATION_HEADER,
};
use axum::extract::{Path, State};
use axum::http::{header::CONTENT_TYPE, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use kxed_core::{accepts, is_safe, AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader};
use serde_json::Value;
use std::sync::Arc;

pub(crate) const API_HEADER: &str = "x-kxed-api";
const JSON: &str = "application/json";

/// `ProcedurePlugin` 在 `start` 时准备好的只读状态，路由闭包与 `rpc describe` 读同一份。
pub struct RpcState {
    pub(crate) api_version: u32,
    pub(crate) config: RpcConfig,
    pub(crate) origins: AllowedOrigins,
    pub(crate) plugin_builtins: bool,
}

impl RpcState {
    /// `rpc describe` 输出的 `api_version`。
    pub fn api_version(&self) -> u32 {
        self.api_version
    }

    pub(crate) fn plugin_builtins(&self) -> bool {
        self.plugin_builtins
    }
}

pub(crate) fn router(state: Arc<RpcState>) -> Router {
    Router::new()
        .route("/_rpc/_describe", get(describe))
        .route("/_rpc/_client.js", get(client_script))
        .route("/_rpc/{name}", any(call))
        .with_state(state)
}

/// 页面里的 `$kxed.rpc`：`/_rpc` 的路径、名字与帧格式都写在这份脚本里，从服务端取才不会和二进制版本错开。
async fn client_script() -> Response {
    (
        [(CONTENT_TYPE, "text/javascript; charset=utf-8")],
        super::CLIENT_SCRIPT,
    )
        .into_response()
}

async fn describe(State(state): State<Arc<RpcState>>, ctx: AppCtx) -> Response {
    match ctx.require_identity().await {
        Ok(_) => {
            let layers = ctx.state::<ProcedureLayers>();
            Json(super::document::describe_with(
                state.api_version,
                layers.as_deref(),
                state.plugin_builtins,
            ))
            .into_response()
        }
        Err(error) => error.into_response(),
    }
}

/// 未知名字与 `internal` 或未启用的内置插件 procedure 回同一个 404，调用方不能凭状态码区分。
async fn call(
    State(state): State<Arc<RpcState>>,
    Path(name): Path<String>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    ctx: AppCtx,
    body: axum::body::Bytes,
) -> Response {
    if method != Method::POST {
        return method_not_allowed();
    }
    let Some(registration) = lookup(&state, &name) else {
        return AppErr::not_found().into_response();
    };
    let cookie = is_cookie_caller(&ctx);
    if let Err(error) = transport_checks(&state, &method, &headers, &uri, cookie) {
        return error.into_response();
    }
    let input = match decode_body(&headers, &body, cookie, true) {
        Ok(input) => input,
        Err(error) => return error.into_response(),
    };
    call_session(ctx, &headers, name, input, registration.descriptor.kind).await
}

pub(crate) fn is_cookie_caller(ctx: &AppCtx) -> bool {
    ctx.identity()
        .is_some_and(|identity| identity.is_cookie_session())
}

pub(crate) async fn call_session(
    ctx: AppCtx,
    headers: &HeaderMap,
    name: String,
    input: Value,
    kind: ProcedureKind,
) -> Response {
    call_session_with_status(ctx, headers, name, input, kind, None).await
}

pub(crate) async fn call_session_with_status(
    ctx: AppCtx,
    headers: &HeaderMap,
    name: String,
    input: Value,
    kind: ProcedureKind,
    status: Option<StatusCode>,
) -> Response {
    let idempotency_key = match IdempotencyKeyHeader::client_key(headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return error.into_response(),
    };
    let text = |header: &str| headers.get(header).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version: text(API_HEADER).and_then(|value| value.trim().parse().ok()),
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: "http",
    };
    let origin = Origin::Remote {
        client_ip: ctx.client_ip(),
    };
    let session = match Session::open(ctx, origin, None, Capabilities::HTTP) {
        Ok(session) => session,
        Err(error) => return error.into_response(),
    };
    let request = CallRequest::new(name, input).with_meta(meta);
    match session.call(request).await {
        Ok(WireOutput::Value(value)) => match status {
            Some(StatusCode::NO_CONTENT) if value.is_null() => {
                StatusCode::NO_CONTENT.into_response()
            }
            Some(code) => (code, Json(value)).into_response(),
            None => Json(value).into_response(),
        },
        Ok(WireOutput::Stream(stream)) => sse(stream, kind),
        Err(error) => error.into_response(),
    }
}

/// 对外的 procedure 才挂 `/_rpc`；`internal`、未启用的内置插件 procedure 与不存在的名字结论相同。
fn lookup(state: &RpcState, name: &str) -> Option<&'static ProcedureRegistration> {
    find_visible(name, state.plugin_builtins)
}

/// `cookie` 为 true 表示身份来自 cookie 会话：只有它会被跨站请求借用，才做来源判定；Bearer 身份由页面脚本显式带上，豁免。
pub(crate) fn transport_checks(
    state: &RpcState,
    method: &Method,
    headers: &HeaderMap,
    uri: &Uri,
    cookie: bool,
) -> Result<(), AppErr> {
    if cookie && !is_safe(method) && !accepts(headers, uri, state.origins.as_slice()) {
        return Err(AppErr::new(
            StatusCode::FORBIDDEN,
            "cross-site requests to a procedure endpoint are refused; send from the app's own origin or use a Bearer token",
        )
        .with_code("rpc_cross_site_denied"));
    }
    if let Some(version) = headers.get(API_HEADER) {
        let sent = version
            .to_str()
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
            .unwrap_or(0);
        if sent < state.config.min_api_version {
            return Err(AppErr::new(
                StatusCode::UPGRADE_REQUIRED,
                format!(
                    "this client was generated for API version {sent}, but the server requires at least {}; regenerate it with `./app rpc ts`",
                    state.config.min_api_version
                ),
            )
            .with_code("rpc_upgrade_required")
            .with_detail("min_api_version", state.config.min_api_version.to_string()));
        }
    }
    Ok(())
}

/// cookie 身份在非空写请求或 `/_rpc` 上必须声明 `application/json`：缺少时浏览器的跨源 POST 不触发预检，等于绕过同源策略。
pub(crate) fn decode_body(
    headers: &HeaderMap,
    body: &[u8],
    cookie: bool,
    require_json_when_empty: bool,
) -> Result<Value, AppErr> {
    match headers.get(CONTENT_TYPE) {
        Some(kind) => {
            let kind = kind.to_str().unwrap_or_default();
            let media = kind.split(';').next().unwrap_or_default().trim();
            if !media.eq_ignore_ascii_case(JSON) {
                return Err(unsupported_media());
            }
        }
        None if cookie && (require_json_when_empty || !body.is_empty()) => {
            return Err(unsupported_media())
        }
        None => {}
    }
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(body).map_err(|error| {
        AppErr::new(
            StatusCode::BAD_REQUEST,
            format!("the request body is not JSON: {error}"),
        )
        .with_code("invalid_json")
    })
}

fn unsupported_media() -> AppErr {
    AppErr::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "procedure HTTP endpoints take application/json",
    )
    .with_code("unsupported_media_type")
}

fn method_not_allowed() -> Response {
    AppErr::new(StatusCode::METHOD_NOT_ALLOWED, "/_rpc takes POST").into_response()
}

pub(crate) fn state_for(
    api_version: u32,
    config: RpcConfig,
    origins: AllowedOrigins,
    plugin_builtins: bool,
) -> Arc<RpcState> {
    Arc::new(RpcState {
        api_version,
        config,
        origins,
        plugin_builtins,
    })
}
