//! JSON-RPC 2.0 单条调用分发：优先自定义处理器与分发器，未命中回退 Procedure 注册表。

use super::error::{into_jsonrpc_error_with, method_not_found};
use super::flexible::{PreparedAuth, try_dispatch_custom};
use super::plugin::JsonRpcState;
use super::types::{JsonRpcResponse, ParsedCall};
use kxed_core::http::HeaderMap;
use kxed_runtime::procedure::{
    CallRequest, Session, TRANSPORT_UNSUPPORTED, WireOutput, find, schema,
};
use serde_json::Value;

pub(crate) async fn dispatch_call(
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
    if !state.procedure_fallback {
        return parsed
            .id
            .map(|id| JsonRpcResponse::err(id, method_not_found(&parsed.method)));
    }
    let session = &prepared_session.session;
    let meta = prepared_session.batch_meta(batch_index);
    let dynamic_fmt = state
        .error_formatter
        .is_none()
        .then(|| {
            session
                .ctx()
                .state::<kxed_core::SharedErrorFormatter>()
                .map(|formatter| (*formatter).clone())
        })
        .flatten();
    let fmt = state.error_formatter.as_ref().or(dynamic_fmt.as_ref());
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
