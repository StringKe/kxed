//! procedure 的 REST 路由投影：`#[query(get = "/...")]`、`#[mutation(post|put|patch|delete = "/...")]`、`#[subscription(get = "/...")]` 挂载为标准 HTTP 路由，合成 URL Path、Query 与 JSON Body 后进入同一条 `execute` 流水线。

mod fields;

use self::fields::InputFields;
use super::http::{
    call_session_with_status, decode_body, is_cookie_caller, transport_checks, RpcState,
};
use crate::procedure::registry::public_list_with;
use crate::procedure::{HttpMethod, ProcedureDescriptor};
use axum::extract::{RawPathParams, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{on, MethodFilter, MethodRouter};
use axum::Router;
use kxed_core::{AppCtx, AppErr};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone)]
struct BoundEndpoint {
    descriptor: &'static ProcedureDescriptor,
    fields: Arc<InputFields>,
    status: Option<StatusCode>,
}

pub(crate) fn router(state: Arc<RpcState>) -> Router {
    let mut by_path: BTreeMap<&'static str, Vec<(HttpMethod, BoundEndpoint)>> = BTreeMap::new();
    for descriptor in public_list_with(state.plugin_builtins()) {
        let Some(route) = descriptor.http else {
            continue;
        };
        let status = route
            .status
            .and_then(|code| StatusCode::from_u16(code).ok());
        let endpoint = BoundEndpoint {
            descriptor,
            fields: Arc::new(InputFields::from_descriptor(descriptor)),
            status,
        };
        by_path
            .entry(route.path)
            .or_default()
            .push((route.method, endpoint));
    }
    let mut router = Router::new();
    for (path, methods) in by_path {
        let mut method_router: Option<MethodRouter<Arc<RpcState>>> = None;
        for (http_method, endpoint) in methods {
            let filter = filter_of(http_method);
            let handler = on(
                filter,
                move |State(state): State<Arc<RpcState>>,
                      params: RawPathParams,
                      method: Method,
                      scheme: kxed_core::RequestScheme,
                      trusted_host: Option<
                    axum::extract::Extension<kxed_core::TrustedForwardedHost>,
                >,
                      headers: HeaderMap,
                      uri: Uri,
                      ctx: AppCtx,
                      body: axum::body::Bytes| {
                    let endpoint = endpoint.clone();
                    async move {
                        serve(
                            state,
                            endpoint,
                            params,
                            method,
                            scheme,
                            trusted_host,
                            headers,
                            uri,
                            ctx,
                            body,
                        )
                        .await
                    }
                },
            );
            method_router = Some(match method_router {
                Some(existing) => existing.merge(handler),
                None => handler,
            });
        }
        if let Some(method_router) = method_router {
            router = router.route(path, method_router);
        }
    }
    router.with_state(state)
}

fn filter_of(method: HttpMethod) -> MethodFilter {
    match method {
        HttpMethod::Get => MethodFilter::GET,
        HttpMethod::Post => MethodFilter::POST,
        HttpMethod::Put => MethodFilter::PUT,
        HttpMethod::Patch => MethodFilter::PATCH,
        HttpMethod::Delete => MethodFilter::DELETE,
    }
}

#[allow(clippy::too_many_arguments)]
async fn serve(
    state: Arc<RpcState>,
    endpoint: BoundEndpoint,
    params: RawPathParams,
    method: Method,
    scheme: kxed_core::RequestScheme,
    trusted_host: Option<axum::extract::Extension<kxed_core::TrustedForwardedHost>>,
    headers: HeaderMap,
    uri: Uri,
    ctx: AppCtx,
    body: axum::body::Bytes,
) -> Response {
    let cookie = is_cookie_caller(&ctx);
    let trusted_host = trusted_host
        .as_ref()
        .map(|axum::extract::Extension(host)| host);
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
    let input = match assemble_input(
        &endpoint.fields,
        &method,
        &headers,
        &uri,
        params,
        &body,
        cookie,
    ) {
        Ok(input) => input,
        Err(error) => return error.into_response(),
    };
    call_session_with_status(
        ctx,
        &headers,
        endpoint.descriptor.name.to_owned(),
        input,
        false,
        endpoint.descriptor,
        endpoint.status,
    )
    .await
}

fn assemble_input(
    fields: &InputFields,
    method: &Method,
    headers: &HeaderMap,
    uri: &Uri,
    params: RawPathParams,
    body: &[u8],
    cookie: bool,
) -> Result<Value, AppErr> {
    let is_get = *method == Method::GET || *method == Method::HEAD;
    if is_get && !body.is_empty() {
        return Err(AppErr::new(
            StatusCode::BAD_REQUEST,
            "GET and HEAD procedure routes take path and query parameters, not a request body",
        )
        .with_code("invalid_json"));
    }
    // `transport_checks` 已拦截跨站 Cookie 写请求，无请求体（如 `POST /orders/{id}/cancel`）时不强制要求 Content-Type。
    let base = if is_get {
        Value::Null
    } else {
        decode_body(headers, body, cookie, false)?.0
    };
    let mut query_pairs = Vec::new();
    if let Some(query) = uri.query().filter(|query| !query.is_empty()) {
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            query_pairs.push((key.into_owned(), value.into_owned()));
        }
    }
    let mut path_pairs: Vec<(String, String)> = Vec::new();
    for (key, value) in &params {
        path_pairs.push((key.to_owned(), decode_path_segment(value)?));
    }
    if query_pairs.is_empty() && path_pairs.is_empty() {
        return Ok(match base {
            Value::Null if fields.expects_object => Value::Object(Map::new()),
            other => other,
        });
    }
    let mut merged = match base {
        Value::Null => Map::new(),
        Value::Object(map) => map,
        _ => {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "a route with path or query parameters requires a JSON object body or an empty body",
            )
            .with_code("invalid_json"));
        }
    };
    for (key, raw) in query_pairs {
        let parsed = fields.parse_scalar(&key, &raw);
        if fields.is_array(&key) {
            match merged
                .entry(key)
                .or_insert_with(|| Value::Array(Vec::new()))
            {
                Value::Array(items) => items.push(parsed),
                slot => *slot = Value::Array(vec![parsed]),
            }
        } else {
            merged.insert(key, parsed);
        }
    }
    for (key, raw) in path_pairs {
        merged.insert(key.clone(), fields.parse_scalar(&key, &raw));
    }
    Ok(Value::Object(merged))
}

fn decode_path_segment(raw: &str) -> Result<String, AppErr> {
    if !raw.contains('%') {
        return Ok(raw.to_owned());
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = bytes
                .get(index + 1..index + 3)
                .and_then(|s| std::str::from_utf8(s).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                .ok_or_else(invalid_path_encoding)?;
            out.push(pair);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| invalid_path_encoding())
}

fn invalid_path_encoding() -> AppErr {
    AppErr::new(
        StatusCode::BAD_REQUEST,
        "the URL path parameter contains invalid percent-encoding or non-UTF-8 bytes",
    )
    .with_code("invalid_request_path")
}
