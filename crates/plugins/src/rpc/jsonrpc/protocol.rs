//! JSON-RPC 2.0 HTTP 协议处理器：支持单条/批量、Notification、方法映射、灵活模式自定义鉴权与非 Procedure 分发。

use super::error::{
    internal_error, into_jsonrpc_error_with, invalid_request, method_not_found, parse_error,
};
use super::flexible::{authenticate, try_dispatch_custom, AuthRejected, PreparedAuth};
use super::plugin::JsonRpcState;
use super::types::{
    parse_call_object, JsonRpcError, JsonRpcId, JsonRpcResponse, ParsedCall, INVALID_PARAMS,
};
use crate::rpc::http::{check_origin, is_json_content};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{
    find, schema, CallRequest, Session, WireOutput, TRANSPORT_UNSUPPORTED,
};
use serde_json::Value;
use std::sync::Arc;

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
    if let Err(error) = check_origin(&parts.headers, &parts.uri, &parts.extensions, "JSON-RPC") {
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
        Value::Array(items) => {
            if !state.batch_enabled {
                return single_error(
                    JsonRpcId::Null,
                    invalid_request("Invalid Request: batch requests are disabled"),
                );
            }
            handle_batch(&state, ctx, &parts.headers, items).await
        }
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
    if let Some(rejection) = validate_call_constraints(state, &parsed) {
        return Json(rejection).into_response();
    }
    let is_notification = parsed.id.is_none();
    let prepared = match authenticate(state, ctx, headers).await {
        Ok(prepared) => prepared,
        Err(AuthRejected::Http(err)) => return err.into_response(),
        Err(AuthRejected::Rpc(err)) => {
            return match parsed.id {
                Some(id) => single_error(id, err),
                None => StatusCode::NO_CONTENT.into_response(),
            };
        }
    };
    let response = dispatch_call(state, &prepared, None, parsed, headers).await;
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
    let auth = authenticate(state, ctx, headers).await;
    if let Err(AuthRejected::Http(err)) = auth {
        return err.into_response();
    }
    let mut responses = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let parsed = match parse_call_object(item) {
            Ok(parsed) => parsed,
            Err(response) => {
                responses.push(*response);
                continue;
            }
        };
        if let Some(rejection) = validate_call_constraints(state, &parsed) {
            responses.push(rejection);
            continue;
        }
        match &auth {
            Ok(prepared) => {
                if let Some(reply) =
                    dispatch_call(state, prepared, Some(index), parsed, headers).await
                {
                    responses.push(reply);
                }
            }
            Err(AuthRejected::Rpc(err)) => {
                if let Some(id) = parsed.id {
                    responses.push(JsonRpcResponse::err(id, err.clone()));
                }
            }
            Err(AuthRejected::Http(_)) => unreachable!(),
        }
    }
    if responses.is_empty() {
        StatusCode::NO_CONTENT.into_response()
    } else {
        Json(responses).into_response()
    }
}

fn validate_call_constraints(state: &JsonRpcState, parsed: &ParsedCall) -> Option<JsonRpcResponse> {
    if !state.notifications_enabled && parsed.id.is_none() {
        return Some(JsonRpcResponse::err(
            JsonRpcId::Null,
            invalid_request("Invalid Request: notifications are not allowed"),
        ));
    }
    if state.require_object_params && !matches!(parsed.params, Some(Value::Object(_))) {
        let id = parsed.id.clone().unwrap_or(JsonRpcId::Null);
        return Some(JsonRpcResponse::err(
            id,
            JsonRpcError::new(
                INVALID_PARAMS,
                "Invalid params: params must be a JSON object",
            ),
        ));
    }
    None
}

async fn dispatch_call(
    state: &JsonRpcState,
    prepared: &PreparedAuth,
    batch_index: Option<usize>,
    parsed: ParsedCall,
    headers: &HeaderMap,
) -> Option<JsonRpcResponse> {
    let resolved = state.resolve_method(&parsed.method);
    if let Some(reply) = try_dispatch_custom(state, prepared, &resolved, &parsed, headers).await {
        return parsed.id.map(|id| match reply {
            Ok(value) => JsonRpcResponse::ok(id, value),
            Err(err) => JsonRpcResponse::err(id, err),
        });
    }
    let PreparedAuth::Procedure(prepared_session) = prepared else {
        return parsed
            .id
            .map(|id| JsonRpcResponse::err(id, method_not_found(&parsed.method)));
    };
    let session = &prepared_session.session;
    let meta = prepared_session.batch_meta(batch_index);
    let fmt = state.error_formatter.as_ref();
    let registration = find(&resolved).filter(|registration| !registration.descriptor.internal);
    let Some(registration) = registration else {
        return parsed.id.map(|id| {
            let error = Session::check_api_version(session.ctx(), meta.api_version).map_or_else(
                |error| into_jsonrpc_error_with(&error, fmt, Some(headers)),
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
            into_jsonrpc_error_with(
                &TRANSPORT_UNSUPPORTED.err("subscriptions are not supported over JSON-RPC"),
                fmt,
                Some(headers),
            ),
        ),
        Err(error) => JsonRpcResponse::err(id, into_jsonrpc_error_with(&error, fmt, Some(headers))),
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

fn single_error(id: JsonRpcId, error: JsonRpcError) -> Response {
    Json(JsonRpcResponse::err(id, error)).into_response()
}
