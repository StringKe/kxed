//! JSON-RPC 2.0 HTTP 协议处理器：支持单条/批量、Notification、严格单请求校验、先鉴权后解析与自定义协议错误格式。

use super::dispatch::dispatch_call;
use super::error::{internal_error, invalid_request, parse_error};
use super::events::{
    auth_http_rejected, emit_call_result, emit_jsonrpc_event, emit_rpc_auth_rejected,
    outcome_from_app_err, subject_of, JsonRpcEvent,
};
use super::flexible::{authenticate, AuthRejected, PreparedAuth};
use super::parse::parse_call_object;
use super::plugin::JsonRpcState;
use super::strict::{JsonRpcProtocolErrorCtx, JsonRpcProtocolErrorKind};
use super::types::{JsonRpcError, JsonRpcId, JsonRpcResponse, ParsedCall, INVALID_PARAMS};
use crate::rpc::http::{check_origin, is_json_content};
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use kxed_core::{AppCtx, AppErr};
use serde_json::Value;
use std::sync::Arc;

pub(crate) async fn handle(State(state): State<Arc<JsonRpcState>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if let Err(error) = check_origin(&parts.headers, &parts.uri, &parts.extensions, "JSON-RPC") {
        emit_jsonrpc_event(
            state.event_hook.as_ref(),
            JsonRpcEvent {
                method: None,
                subject: None,
                request_id: None,
                batch_size: None,
                outcome: outcome_from_app_err(&error),
                error_code: error.code().map(str::to_owned),
            },
        );
        return error.into_response();
    }
    let Ok(ctx) = AppCtx::from_extensions(&parts.extensions) else {
        return protocol_error(
            &state,
            JsonRpcProtocolErrorKind::InternalError,
            JsonRpcId::Null,
            internal_error("request context is missing"),
            &parts.headers,
        );
    };
    let req_id = ctx.request_context().map(|req| req.request_id().to_owned());
    let pre_auth = if state.auth_before_parse {
        match authenticate(&state, ctx.clone(), &parts.headers).await {
            Ok(prepared) => Some(prepared),
            Err(AuthRejected::Http(err)) => {
                return auth_http_rejected(&state, err, None, req_id, None);
            }
            Err(AuthRejected::Rpc(err)) => {
                emit_rpc_auth_rejected(&state, &err, None, req_id, None);
                return single_error(JsonRpcId::Null, err);
            }
        }
    } else {
        None
    };
    if !is_json_content(&parts.headers) {
        return AppErr::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "JSON-RPC HTTP endpoint takes application/json",
        )
        .with_code("unsupported_media_type")
        .into_response();
    }
    let bytes = match to_bytes(body, state.max_body_bytes).await {
        Ok(bytes) => bytes,
        Err(error) => {
            let (kind, message) = if super::parse::is_length_limit_error(&error) {
                (
                    JsonRpcProtocolErrorKind::BodyTooLarge,
                    "Parse error: body exceeds limit",
                )
            } else {
                (
                    JsonRpcProtocolErrorKind::BodyUnreadable,
                    "Parse error: body unreadable",
                )
            };
            return protocol_error(
                &state,
                kind,
                JsonRpcId::Null,
                parse_error(message),
                &parts.headers,
            );
        }
    };
    let payload = match super::parse::parse_body(&state, &bytes) {
        Ok(payload) => payload,
        Err((kind, error)) => {
            return protocol_error(&state, kind, JsonRpcId::Null, error, &parts.headers);
        }
    };
    match payload {
        Value::Object(_) => handle_single(&state, ctx, &parts.headers, payload, pre_auth).await,
        Value::Array(items) => {
            if !state.batch_enabled {
                return protocol_error(
                    &state,
                    JsonRpcProtocolErrorKind::InvalidRequest,
                    JsonRpcId::Null,
                    invalid_request("Invalid Request: batch requests are disabled"),
                    &parts.headers,
                );
            }
            handle_batch(&state, ctx, &parts.headers, items, pre_auth).await
        }
        _ => protocol_error(
            &state,
            JsonRpcProtocolErrorKind::InvalidRequest,
            JsonRpcId::Null,
            invalid_request("Invalid Request: expected object or array"),
            &parts.headers,
        ),
    }
}

async fn handle_single(
    state: &JsonRpcState,
    ctx: AppCtx,
    headers: &HeaderMap,
    raw: Value,
    pre_auth: Option<PreparedAuth>,
) -> Response {
    let parsed = match parse_call_object(raw, state.strict_single.as_ref()) {
        Ok(parsed) => parsed,
        Err(response) => {
            let error = response
                .error
                .unwrap_or_else(|| invalid_request("Invalid Request"));
            return protocol_error(
                state,
                JsonRpcProtocolErrorKind::InvalidRequest,
                response.id,
                error,
                headers,
            );
        }
    };
    if let Some((kind, id, error)) = validate_call_constraints(state, &parsed) {
        return protocol_error(state, kind, id, error, headers);
    }
    let is_notification = parsed.id.is_none();
    let req_id = ctx.request_context().map(|req| req.request_id().to_owned());
    let method_name = parsed.method.clone();
    let prepared = match pre_auth {
        Some(prepared) => prepared,
        None => match authenticate(state, ctx, headers).await {
            Ok(prepared) => prepared,
            Err(AuthRejected::Http(err)) => {
                return auth_http_rejected(state, err, Some(method_name), req_id, None);
            }
            Err(AuthRejected::Rpc(err)) => {
                emit_rpc_auth_rejected(state, &err, Some(method_name), req_id, None);
                return match parsed.id {
                    Some(id) => single_error(id, err),
                    None => StatusCode::NO_CONTENT.into_response(),
                };
            }
        },
    };
    let subject = subject_of(&prepared);
    let response = dispatch_call(state, &prepared, None, parsed, headers).await;
    emit_call_result(
        state,
        &method_name,
        subject,
        req_id,
        None,
        response.as_ref(),
    );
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
    pre_auth: Option<PreparedAuth>,
) -> Response {
    if items.is_empty() {
        return protocol_error(
            state,
            JsonRpcProtocolErrorKind::InvalidRequest,
            JsonRpcId::Null,
            invalid_request("Invalid Request: batch must not be empty"),
            headers,
        );
    }
    if items.len() > state.max_batch_size {
        return protocol_error(
            state,
            JsonRpcProtocolErrorKind::InvalidRequest,
            JsonRpcId::Null,
            invalid_request(&format!(
                "Invalid Request: batch size {} exceeds limit {}",
                items.len(),
                state.max_batch_size
            )),
            headers,
        );
    }
    let req_id = ctx.request_context().map(|req| req.request_id().to_owned());
    let batch_len = items.len();
    let auth = match pre_auth {
        Some(prepared) => Ok(prepared),
        None => authenticate(state, ctx, headers).await,
    };
    if let Err(AuthRejected::Http(err)) = auth {
        return auth_http_rejected(state, err, None, req_id, Some(batch_len));
    }
    if let Err(AuthRejected::Rpc(err)) = &auth {
        emit_rpc_auth_rejected(state, err, None, req_id.clone(), Some(batch_len));
    }
    let mut responses = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let parsed = match parse_call_object(item, state.strict_single.as_ref()) {
            Ok(parsed) => parsed,
            Err(response) => {
                responses.push(*response);
                continue;
            }
        };
        if let Some((_, id, error)) = validate_call_constraints(state, &parsed) {
            responses.push(JsonRpcResponse::err(id, error));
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

fn validate_call_constraints(
    state: &JsonRpcState,
    parsed: &ParsedCall,
) -> Option<(JsonRpcProtocolErrorKind, JsonRpcId, JsonRpcError)> {
    if !state.notifications_enabled && parsed.id.is_none() {
        return Some((
            JsonRpcProtocolErrorKind::InvalidRequest,
            JsonRpcId::Null,
            invalid_request("Invalid Request: notifications are not allowed"),
        ));
    }
    if state.require_params_field && parsed.params.is_none() {
        let id = parsed.id.clone().unwrap_or(JsonRpcId::Null);
        return Some((
            JsonRpcProtocolErrorKind::InvalidRequest,
            id,
            invalid_request("Invalid Request: params field is required"),
        ));
    }
    if state.require_object_params && !matches!(parsed.params, Some(Value::Object(_))) {
        let id = parsed.id.clone().unwrap_or(JsonRpcId::Null);
        return Some((
            JsonRpcProtocolErrorKind::InvalidParams,
            id,
            JsonRpcError::new(
                INVALID_PARAMS,
                "Invalid params: params must be a JSON object",
            ),
        ));
    }
    None
}

fn protocol_error(
    state: &JsonRpcState,
    kind: JsonRpcProtocolErrorKind,
    id: JsonRpcId,
    error: JsonRpcError,
    headers: &HeaderMap,
) -> Response {
    if let Some(formatter) = &state.protocol_error_formatter {
        return formatter.format(JsonRpcProtocolErrorCtx {
            kind,
            id,
            error,
            headers,
        });
    }
    single_error(id, error)
}

fn single_error(id: JsonRpcId, error: JsonRpcError) -> Response {
    Json(JsonRpcResponse::err(id, error)).into_response()
}
