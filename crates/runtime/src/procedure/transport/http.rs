//! `POST /_rpc/{name}`：JSON 进，结果或元素流出。检查都在 `execute` 里，这里只做传输层的事：内容类型、CSRF、版本头、名字查找与流的帧编码。

use super::config::RpcConfig;
use super::stream::sse;
use crate::procedure::registry::find_visible;
use crate::procedure::{
    CONFIRMATION_HEADER, CallMeta, CallRequest, Capabilities, Delivery, Origin,
    ProcedureDescriptor, ProcedureLayers, ProcedureRegistration, Session, WireOutput,
};
use bytes::Bytes;
use kxed_core::http::extract::{Extension, Path, State};
use kxed_core::http::response::{IntoResponse, Json, Response};
use kxed_core::http::router::{Router, any, get};
use kxed_core::http::{HeaderMap, Method, StatusCode, Uri, header::CONTENT_TYPE};
use kxed_core::{
    AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme, TrustedForwardedHost,
    accepts_with_trusted_host, is_safe,
};
use serde_json::Value;
use std::sync::Arc;

const JSON: &str = "application/json";
const LAST_EVENT_ID_HEADER: &str = "last-event-id";

/// `ProcedurePlugin` 启动时发布的只读状态，供 HTTP 路由和传输会话读取。
pub struct RpcState {
    pub(crate) api_version: u32,
    pub(crate) config: RpcConfig,
    pub(crate) origins: AllowedOrigins,
    pub(crate) plugin_builtins: bool,
}

impl RpcState {
    /// 服务端声明的 `api_version`。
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

/// 客户端版本可用时，未知名字、`internal` 与未启用的内置 procedure 返回同一个 404。
#[allow(clippy::too_many_arguments)]
async fn call(
    State(state): State<Arc<RpcState>>,
    Path(name): Path<String>,
    method: Method,
    scheme: RequestScheme,
    trusted_host: Option<Extension<TrustedForwardedHost>>,
    headers: HeaderMap,
    uri: Uri,
    ctx: AppCtx,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return method_not_allowed();
    }
    let Some(registration) = lookup(&state, &name) else {
        return state
            .config
            .check_api_version(CallMeta::api_version_from_headers(&headers))
            .err()
            .unwrap_or_else(AppErr::not_found)
            .into_response();
    };
    let cookie = is_cookie_caller(&ctx);
    let trusted_host = trusted_host.as_ref().map(|Extension(host)| host);
    if let Err(error) = transport_checks(
        &state,
        &method,
        &headers,
        &uri,
        cookie,
        Some(scheme),
        trusted_host,
    ) {
        return error.into_response();
    }
    let (input, input_omitted) = match decode_body(&headers, &body, cookie, true) {
        Ok(input) => input,
        Err(error) => return error.into_response(),
    };
    call_session_with_status(
        ctx,
        &headers,
        name,
        input,
        input_omitted,
        registration.descriptor,
        None,
    )
    .await
}

pub(crate) fn is_cookie_caller(ctx: &AppCtx) -> bool {
    ctx.identity()
        .is_some_and(|identity| identity.is_cookie_session())
}

pub(crate) async fn call_session_with_status(
    ctx: AppCtx,
    headers: &HeaderMap,
    name: String,
    input: Value,
    input_omitted: bool,
    descriptor: &'static ProcedureDescriptor,
    status: Option<StatusCode>,
) -> Response {
    let idempotency_key = match IdempotencyKeyHeader::client_key(headers) {
        Ok(key) => key.map(Into::into),
        Err(error) => return error.into_response(),
    };
    let (resume_from, resume_epoch) =
        if descriptor.stream && descriptor.delivery == Delivery::Reliable {
            match resume_from_headers(headers) {
                Ok(Some((epoch, seq))) => (Some(seq), epoch),
                Ok(None) => (None, None),
                Err(error) => return error.into_response(),
            }
        } else {
            (None, None)
        };
    let text = |header: &str| headers.get(header).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version: CallMeta::api_version_from_headers(headers),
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
    let request = CallRequest::new(name, input)
        .with_omitted_input(input_omitted)
        .with_meta(meta)
        .resume_from(resume_from)
        .resume_epoch(resume_epoch);
    match session.call(request).await {
        Ok(WireOutput::Value(value)) => match status {
            Some(StatusCode::NO_CONTENT) if value.is_null() => {
                StatusCode::NO_CONTENT.into_response()
            }
            Some(code) => (code, Json(value)).into_response(),
            None => Json(value).into_response(),
        },
        Ok(WireOutput::Stream(stream)) => sse(stream, descriptor.kind),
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
    scheme: Option<RequestScheme>,
    trusted_host: Option<&TrustedForwardedHost>,
) -> Result<(), AppErr> {
    if cookie
        && !is_safe(method)
        && !accepts_with_trusted_host(headers, uri, state.origins.as_slice(), scheme, trusted_host)
    {
        return Err(AppErr::new(
            StatusCode::FORBIDDEN,
            "cross-site requests to a procedure endpoint are refused; send from the app's own origin or use a Bearer token",
        )
        .with_code("rpc_cross_site_denied"));
    }
    state
        .config
        .check_api_version(CallMeta::api_version_from_headers(headers))
}

/// cookie 身份在非空写请求或 `/_rpc` 上必须声明 `application/json`：缺少时浏览器的跨源 POST 不触发预检，等于绕过同源策略。
pub(crate) fn decode_body(
    headers: &HeaderMap,
    body: &[u8],
    cookie: bool,
    require_json_when_empty: bool,
) -> Result<(Value, bool), AppErr> {
    match headers.get(CONTENT_TYPE) {
        Some(kind) => {
            let kind = kind.to_str().unwrap_or_default();
            let media = kind.split(';').next().unwrap_or_default().trim();
            if !media.eq_ignore_ascii_case(JSON) {
                return Err(unsupported_media());
            }
        }
        None if cookie && (require_json_when_empty || !body.is_empty()) => {
            return Err(unsupported_media());
        }
        None => {}
    }
    if body.is_empty() {
        return Ok((Value::Null, true));
    }
    serde_json::from_slice(body)
        .map(|value| (value, false))
        .map_err(|error| {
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

pub(super) fn valid_epoch(epoch: &str) -> bool {
    (1..=64).contains(&epoch.len())
        && epoch
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn resume_from_headers(headers: &HeaderMap) -> Result<Option<(Option<String>, u64)>, AppErr> {
    let Some(value) = headers.get(LAST_EVENT_ID_HEADER) else {
        return Ok(None);
    };
    let raw = value.to_str().map_err(|_| invalid_last_event_id())?.trim();
    if let Some((epoch, seq_raw)) = raw.split_once(':') {
        if !valid_epoch(epoch) {
            return Err(invalid_last_event_id());
        }
        let seq = seq_raw
            .parse::<u64>()
            .map_err(|_| invalid_last_event_id())?;
        return Ok(Some((Some(epoch.to_owned()), seq)));
    }
    let seq = raw.parse::<u64>().map_err(|_| invalid_last_event_id())?;
    Ok(Some((None, seq)))
}

fn invalid_last_event_id() -> AppErr {
    AppErr::new(
        StatusCode::BAD_REQUEST,
        "Last-Event-ID must be a non-negative integer sequence number or <epoch>:<seq> cursor",
    )
    .with_code("invalid_last_event_id")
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
