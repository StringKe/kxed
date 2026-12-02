//! JSON-RPC 2.0 HTTP 协议处理器：支持单条与批量调用、Notification、方法映射并复用 `Session::call` 8 步流水线。

use super::error::{
    internal_error, into_jsonrpc_error, invalid_request, method_not_found, parse_error,
};
use super::idempotency::derive_batch_key;
use super::plugin::JsonRpcState;
use super::types::{parse_call_object, JsonRpcId, JsonRpcResponse, ParsedCall};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::{
    accepts_with_scheme, AllowedOrigins, AppCtx, AppErr, IdempotencyKeyHeader, RequestScheme,
};
use kxed_runtime::procedure::{
    find, schema, BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Origin,
    Session, WireOutput, CONFIRMATION_HEADER, TRANSPORT_UNSUPPORTED,
};
use serde_json::Value;
use std::sync::Arc;

const JSON_MEDIA: &str = "application/json";

pub(crate) async fn handle(State(state): State<Arc<JsonRpcState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if !is_json_content(&parts.headers) {
        return AppErr::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "JSON-RPC HTTP endpoint takes application/json",
        )
        .with_code("unsupported_media_type")
        .into_response();
    }
    if let Err(error) = check_origin(&parts.headers, &parts.uri, &parts.extensions) {
        return error.into_response();
    }
    let Ok(bytes) = to_bytes(body, state.max_body_bytes).await else {
        return single_error(JsonRpcId::Null, parse_error("Parse error: body unreadable"));
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&bytes) else {
        return single_error(JsonRpcId::Null, parse_error("Parse error: invalid JSON"));
    };
    let Ok(ctx) = AppCtx::from_extensions(&parts.extensions) else {
        return single_error(
            JsonRpcId::Null,
            internal_error("request context is missing"),
        );
    };
    match payload {
        Value::Object(_) => handle_single(&state, ctx, &parts.headers, payload).await,
        Value::Array(items) => handle_batch(&state, ctx, &parts.headers, items).await,
        _ => single_error(
            JsonRpcId::Null,
            invalid_request("Invalid Request: expected object or array"),
        ),
    }
}

async fn handle_single(
    state: &JsonRpcState,
    ctx: AppCtx,
    headers: &HeaderMap,
    raw: Value,
) -> Response {
    let parsed = match parse_call_object(raw) {
        Ok(parsed) => parsed,
        Err(response) => return Json(*response).into_response(),
    };
    let is_notification = parsed.id.is_none();
    let prepared = match prepare_session(ctx, headers).await {
        Ok(prepared) => prepared,
        Err(error) => {
            return match parsed.id {
                Some(id) => single_error(id, into_jsonrpc_error(&error)),
                None => StatusCode::NO_CONTENT.into_response(),
            };
        }
    };
    let response = dispatch_call(state, &prepared.session, prepared.meta, parsed).await;
    if is_notification {
        StatusCode::NO_CONTENT.into_response()
    } else {
        match response {
            Some(reply) => Json(reply).into_response(),
            None => StatusCode::NO_CONTENT.into_response(),
        }
    }
}

async fn handle_batch(
    state: &JsonRpcState,
    ctx: AppCtx,
    headers: &HeaderMap,
    items: Vec<Value>,
) -> Response {
    if items.is_empty() {
        return single_error(
            JsonRpcId::Null,
            invalid_request("Invalid Request: batch must not be empty"),
        );
    }
    if items.len() > state.max_batch_size {
        return single_error(
            JsonRpcId::Null,
            invalid_request(&format!(
                "Invalid Request: batch size {} exceeds limit {}",
                items.len(),
                state.max_batch_size
            )),
        );
    }
    let prepared = prepare_session(ctx, headers).await;
    let mut responses = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let parsed = match parse_call_object(item) {
            Ok(parsed) => parsed,
            Err(response) => {
                responses.push(*response);
                continue;
            }
        };
        match &prepared {
            Ok(prepared) => {
                let meta = prepared.batch_meta(index);
                if let Some(reply) = dispatch_call(state, &prepared.session, meta, parsed).await {
                    responses.push(reply);
                }
            }
            Err(error) => {
                if let Some(id) = parsed.id {
                    responses.push(JsonRpcResponse::err(id, into_jsonrpc_error(error)));
                }
            }
        }
    }
    if responses.is_empty() {
        StatusCode::NO_CONTENT.into_response()
    } else {
        Json(responses).into_response()
    }
}

struct PreparedSession {
    session: Session,
    meta: CallMeta,
}

impl PreparedSession {
    fn batch_meta(&self, index: usize) -> CallMeta {
        let mut meta = self.meta.clone();
        if let Some(base) = self.meta.idempotency_key.as_deref() {
            meta.idempotency_key = Some(Arc::from(derive_batch_key(base, index)));
        }
        meta
    }
}

async fn prepare_session(ctx: AppCtx, headers: &HeaderMap) -> Result<PreparedSession, AppErr> {
    let client_ip = ctx.client_ip();
    let credential = resolve_credential(&ctx, headers).await?;
    let idempotency_key = IdempotencyKeyHeader::client_key(headers)?.map(Into::into);
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let meta = CallMeta {
        idempotency_key,
        api_version: CallMeta::api_version_from_headers(headers),
        confirmation: text(CONFIRMATION_HEADER).map(Into::into),
        transport: Capabilities::JSONRPC.name,
    };
    let session = Session::open(
        ctx,
        Origin::Remote { client_ip },
        credential,
        Capabilities::JSONRPC,
    )?;
    Ok(PreparedSession { session, meta })
}

async fn dispatch_call(
    state: &JsonRpcState,
    session: &Session,
    meta: CallMeta,
    parsed: ParsedCall,
) -> Option<JsonRpcResponse> {
    let resolved = state.resolve_method(&parsed.method);
    let registration = find(&resolved).filter(|registration| !registration.descriptor.internal);
    let Some(registration) = registration else {
        return parsed.id.map(|id| {
            let error = Session::check_api_version(session.ctx(), meta.api_version).map_or_else(
                |error| into_jsonrpc_error(&error),
                |()| method_not_found(&parsed.method),
            );
            JsonRpcResponse::err(id, error)
        });
    };
    let input_omitted = parsed.params.is_none();
    let input = adapt_params(parsed.params, registration.descriptor.input);
    let request = CallRequest::new(resolved.into_owned(), input)
        .with_meta(meta)
        .with_omitted_input(input_omitted);
    let outcome = session.call(request).await;
    let id = parsed.id?;
    let response = match outcome {
        Ok(WireOutput::Value(value)) => JsonRpcResponse::ok(id, value),
        Ok(WireOutput::Stream(_)) => JsonRpcResponse::err(
            id,
            into_jsonrpc_error(
                &TRANSPORT_UNSUPPORTED.err("subscriptions are not supported over JSON-RPC"),
            ),
        ),
        Err(error) => JsonRpcResponse::err(id, into_jsonrpc_error(&error)),
    };
    Some(response)
}

/// 无入参 procedure 兼容客户端省略 `params`、`params: null` 与 `params: []`（常见于老 PHP JSON-RPC 客户端）。
fn adapt_params(params: Option<Value>, input_schema: fn() -> Value) -> Value {
    match params {
        None => Value::Null,
        Some(Value::Array(items)) if items.is_empty() && accepts_unit(input_schema) => Value::Null,
        Some(other) => other,
    }
}

fn accepts_unit(input_schema: fn() -> Value) -> bool {
    schema::normalize(&input_schema())
        .ok()
        .and_then(|set| {
            set.root
                .get("type")
                .and_then(Value::as_str)
                .map(|kind| kind == "null")
        })
        .unwrap_or(false)
}

async fn resolve_credential(
    ctx: &AppCtx,
    headers: &HeaderMap,
) -> Result<Option<Credential>, AppErr> {
    if ctx.identity().is_some() {
        return Ok(None);
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("Bearer")
                .then_some(token.trim())
        })
        .filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Ok(None);
    };
    let Some(resolution) = ctx.state::<BearerResolution>() else {
        return Err(AppErr::wiring(
            "a JSON-RPC bearer needs AuthPlugin; register it to accept credentials",
        ));
    };
    let identity = resolution.resolve(Arc::from(token)).await?;
    Ok(Some(Credential {
        guard: identity.guard().clone(),
        auth_session: Arc::from(identity.auth_session().unwrap_or(identity.subject())),
        subject: Arc::from(identity.subject()),
        tenant: identity.tenant().map(Arc::from),
    }))
}

fn single_error(id: JsonRpcId, error: super::types::JsonRpcError) -> Response {
    Json(JsonRpcResponse::err(id, error)).into_response()
}

fn is_json_content(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(JSON_MEDIA))
}

fn check_origin(
    headers: &HeaderMap,
    uri: &Uri,
    extensions: &axum::http::Extensions,
) -> Result<(), AppErr> {
    let Ok(ctx) = AppCtx::from_extensions(extensions) else {
        return Ok(());
    };
    let cookie = ctx
        .identity()
        .is_some_and(|identity| identity.is_cookie_session());
    let browser_headers =
        headers.contains_key(header::ORIGIN) || headers.contains_key("sec-fetch-site");
    if !cookie && !browser_headers {
        return Ok(());
    }
    let allowed = ctx.state::<AllowedOrigins>().unwrap_or_default();
    let scheme = RequestScheme::from_extensions(extensions);
    if accepts_with_scheme(headers, uri, allowed.as_slice(), Some(scheme)) {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::FORBIDDEN,
        "cross-site requests to the JSON-RPC endpoint are refused; send from the app's own origin or use a Bearer token",
    )
    .with_code("rpc_cross_site_denied"))
}
