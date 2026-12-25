//! JSON-RPC 2.0 统一脱敏事件发射钩子与 401 `WWW-Authenticate` 辅助。

use super::flexible::PreparedAuth;
use super::plugin::JsonRpcState;
use super::types::{JsonRpcError, JsonRpcResponse};
use axum::http::header::WWW_AUTHENTICATE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use kxed_core::plugin::{PluginError, PluginResult};
use serde_json::Value;
use std::sync::Arc;

/// JSON-RPC 调用或鉴权事件结果分类（脱敏摘要）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonRpcEventOutcome {
    /// 调用已放行并成功返回结果。
    Allowed,
    /// 认证缺失、失效或凭据不合法。
    Unauthenticated,
    /// 认证通过但无权执行目标方法或跨站被拒。
    Forbidden,
    /// 认证或下游依赖不可用（fail-closed）。
    Unavailable,
    /// 协议级解析或结构约束错误（`-32700` / `-32600` / `-32602`）。
    ProtocolError,
    /// 方法未找到或业务执行错误。
    Error,
}

/// JSON-RPC 脱敏事件载荷（严禁携带 Bearer 令牌、Cookie 或原始请求参数）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JsonRpcEvent {
    pub method: Option<String>,
    pub subject: Option<String>,
    pub request_id: Option<String>,
    pub batch_size: Option<usize>,
    pub outcome: JsonRpcEventOutcome,
    pub error_code: Option<String>,
}

/// JSON-RPC 脱敏事件发射钩子：预留给宿主桥接 `EventEmitter`、审计管线或指标采集。
pub trait JsonRpcEventHook: Send + Sync + 'static {
    fn on_event(&self, event: JsonRpcEvent);
}

impl<F> JsonRpcEventHook for F
where
    F: Fn(JsonRpcEvent) + Send + Sync + 'static,
{
    fn on_event(&self, event: JsonRpcEvent) {
        self(event);
    }
}

pub(crate) type SharedJsonRpcEventHook = Arc<dyn JsonRpcEventHook>;

pub(crate) fn emit_jsonrpc_event(hook: Option<&SharedJsonRpcEventHook>, event: JsonRpcEvent) {
    if let Some(hook) = hook {
        hook.on_event(event);
    }
}

pub(crate) fn outcome_from_app_err(error: &AppErr) -> JsonRpcEventOutcome {
    match error.status() {
        StatusCode::UNAUTHORIZED => JsonRpcEventOutcome::Unauthenticated,
        StatusCode::FORBIDDEN => JsonRpcEventOutcome::Forbidden,
        StatusCode::SERVICE_UNAVAILABLE => JsonRpcEventOutcome::Unavailable,
        _ => JsonRpcEventOutcome::Error,
    }
}

pub(crate) fn outcome_from_rpc_code(code: i64) -> JsonRpcEventOutcome {
    match code {
        -32001 => JsonRpcEventOutcome::Unauthenticated,
        -32003 => JsonRpcEventOutcome::Forbidden,
        -32053 => JsonRpcEventOutcome::Unavailable,
        -32700 | -32600 | -32602 => JsonRpcEventOutcome::ProtocolError,
        _ => JsonRpcEventOutcome::Error,
    }
}

pub(crate) fn validate_resource_metadata_url(url: &str) -> PluginResult {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\')
    {
        return Err(PluginError::config(
            "jsonrpc resource_metadata_url must be a non-empty printable ASCII URL without quotes or backslashes",
        ));
    }
    Ok(())
}

/// 若 HTTP 响应为 401 且配置了 RFC 9728 `resource_metadata_url`，写入标准 `WWW-Authenticate` 响应头。
pub(crate) fn attach_www_authenticate(
    response: &mut Response,
    resource_metadata_url: Option<&str>,
) {
    if response.status() != StatusCode::UNAUTHORIZED {
        return;
    }
    let Some(url) = resource_metadata_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let sanitized: String = url
        .chars()
        .filter(|ch| ch.is_ascii_graphic())
        .map(|ch| match ch {
            '"' | '\\' => '\'',
            other => other,
        })
        .collect();
    let header_value = format!("Bearer error=\"invalid_token\", resource_metadata=\"{sanitized}\"");
    if let Ok(value) = HeaderValue::from_str(&header_value) {
        response.headers_mut().insert(WWW_AUTHENTICATE, value);
    }
}

pub(crate) fn auth_http_rejected(
    state: &JsonRpcState,
    err: AppErr,
    method: Option<String>,
    request_id: Option<String>,
    batch_size: Option<usize>,
) -> Response {
    emit_jsonrpc_event(
        state.event_hook.as_ref(),
        JsonRpcEvent {
            method,
            subject: None,
            request_id,
            batch_size,
            outcome: outcome_from_app_err(&err),
            error_code: err.code().map(str::to_owned),
        },
    );
    let mut response = err.into_response();
    attach_www_authenticate(&mut response, state.resource_metadata_url.as_deref());
    response
}

pub(crate) fn emit_rpc_auth_rejected(
    state: &JsonRpcState,
    err: &JsonRpcError,
    method: Option<String>,
    request_id: Option<String>,
    batch_size: Option<usize>,
) {
    emit_jsonrpc_event(
        state.event_hook.as_ref(),
        JsonRpcEvent {
            method,
            subject: None,
            request_id,
            batch_size,
            outcome: outcome_from_rpc_code(err.code),
            error_code: extract_rpc_error_code(err),
        },
    );
}

pub(crate) fn emit_call_result(
    state: &JsonRpcState,
    method: &str,
    subject: Option<String>,
    request_id: Option<String>,
    batch_size: Option<usize>,
    reply: Option<&JsonRpcResponse>,
) {
    let (outcome, error_code) = match reply.and_then(|r| r.error.as_ref()) {
        None => (JsonRpcEventOutcome::Allowed, None),
        Some(err) => (outcome_from_rpc_code(err.code), extract_rpc_error_code(err)),
    };
    emit_jsonrpc_event(
        state.event_hook.as_ref(),
        JsonRpcEvent {
            method: Some(method.to_owned()),
            subject,
            request_id,
            batch_size,
            outcome,
            error_code,
        },
    );
}

fn extract_rpc_error_code(err: &JsonRpcError) -> Option<String> {
    err.data
        .as_ref()
        .and_then(|d| d.get("code").or_else(|| d.get("reason")))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

pub(crate) fn subject_of(prepared: &PreparedAuth) -> Option<String> {
    match prepared {
        PreparedAuth::Custom { caller, .. } => Some(caller.subject.clone()),
        PreparedAuth::Procedure(p) => p.session.ctx().identity().map(|id| id.subject().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::jsonrpc::{
        JsonRpcAuthFailure, JsonRpcAuthenticator, JsonRpcCaller, JsonRpcRouter,
    };
    use axum::body::Body;
    use axum::http::Request;
    use kxed_core::plugin::AppState;
    use kxed_core::{AppCtx, RequestContext};
    use serde_json::json;
    use std::sync::Mutex;
    use tower::ServiceExt;

    struct RejectAuth;
    impl JsonRpcAuthenticator for RejectAuth {
        fn authenticate<'a>(
            &'a self,
            _ctx: &'a AppCtx,
            headers: &'a axum::http::HeaderMap,
        ) -> crate::rpc::jsonrpc::JsonRpcFuture<'a, Result<JsonRpcCaller, JsonRpcAuthFailure>>
        {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            Box::pin(async move {
                match auth.as_deref() {
                    Some("Bearer tok-expired-secret-999") => {
                        Err(JsonRpcAuthFailure::authentication_expired())
                    }
                    Some("Bearer tok-ok-secret-111") => Ok(JsonRpcCaller::new("svc-1")),
                    _ => Err(JsonRpcAuthFailure::unauthenticated()),
                }
            })
        }
    }

    #[tokio::test]
    async fn jsonrpc_auth_failures_attach_www_authenticate_and_emit_desensitized_events() {
        let events: Arc<Mutex<Vec<JsonRpcEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let router = JsonRpcRouter::new()
            .with_authenticator(Arc::new(RejectAuth))
            .with_resource_metadata_url(
                "https://api.example.com/.well-known/oauth-protected-resource",
            )
            .with_event_hook(move |ev: JsonRpcEvent| sink.lock().unwrap().push(ev))
            .with_method_handler("demo.ping", |_| async { Ok(json!({ "ok": true })) })
            .into_router()
            .unwrap();

        let make_req = |token: Option<&str>| {
            let mut builder = Request::builder()
                .method("POST")
                .uri("/jsonrpc")
                .header("content-type", "application/json");
            if let Some(t) = token {
                builder = builder.header("authorization", format!("Bearer {t}"));
            }
            let mut req = builder
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "id": 1, "method": "demo.ping", "params": { "secret": "s" } })
                        .to_string(),
                ))
                .unwrap();
            req.extensions_mut()
                .insert(RequestContext::new("req-jrpc-1", AppState::default()));
            req
        };

        let resp = router
            .clone()
            .oneshot(make_req(Some("tok-expired-secret-999")))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert!(
            resp.headers()
                .get(WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("resource_metadata="))
        );

        let resp_ok = router
            .clone()
            .oneshot(make_req(Some("tok-ok-secret-111")))
            .await
            .unwrap();
        assert_eq!(resp_ok.status(), StatusCode::OK);

        let list = events.lock().unwrap().clone();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].outcome, JsonRpcEventOutcome::Unauthenticated);
        assert_eq!(
            list[0].error_code.as_deref(),
            Some("authentication_expired")
        );
        assert_eq!(list[1].outcome, JsonRpcEventOutcome::Allowed);
        assert_eq!(list[1].subject.as_deref(), Some("svc-1"));
        assert!(!format!("{list:?}").contains("tok-expired-secret-999"));
        assert!(!format!("{list:?}").contains("tok-ok-secret-111"));
        assert!(!format!("{list:?}").contains("secret"));
    }
}
