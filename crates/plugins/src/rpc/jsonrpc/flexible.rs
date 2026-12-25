//! JSON-RPC 2.0 灵活模式扩展：自定义鉴权提取器、非 Procedure 自定义分发器与认证会话构建辅助。

use super::error::into_jsonrpc_error_with;
use super::idempotency::derive_batch_key;
use super::plugin::JsonRpcState;
use super::types::{JsonRpcError, JsonRpcId, ParsedCall};
use crate::rpc::http::resolve_bearer_credential;
use axum::http::HeaderMap;
use kxed_core::{AppCtx, AppErr, IdempotencyKeyHeader};
use kxed_runtime::procedure::{CONFIRMATION_HEADER, CallMeta, Capabilities, Origin, Session};
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type JsonRpcFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 自定义鉴权通过后透传给方法分发器的调用方画像。
#[derive(Clone, Debug, PartialEq)]
pub struct JsonRpcCaller {
    pub subject: String,
    pub scopes: Vec<String>,
    pub metadata: Value,
}

impl JsonRpcCaller {
    pub fn new(subject: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            scopes: Vec::new(),
            metadata: Value::Null,
        }
    }

    #[must_use]
    pub fn with_scopes<I, S>(mut self, scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scopes = scopes.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn with_metadata(mut self, metadata: Value) -> Self {
        self.metadata = metadata;
        self
    }

    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

/// 自定义鉴权失败的响应形态：既支持直接返回 HTTP 401/403，也支持包成 HTTP 200 JSON-RPC 错误信封。
#[derive(Debug)]
pub enum JsonRpcAuthFailure {
    /// 直接作为 HTTP 错误响应返回（如 HTTP 401 + 统一业务错误体）。
    HttpResponse(AppErr),
    /// 解析完请求 `id` 后按 HTTP 200 返回标准 JSON-RPC 错误对象。
    RpcError(JsonRpcError),
}

impl JsonRpcAuthFailure {
    pub fn http(err: AppErr) -> Self {
        Self::HttpResponse(err)
    }

    pub fn rpc(err: JsonRpcError) -> Self {
        Self::RpcError(err)
    }

    /// 构造标准未认证失败（HTTP 401 `unauthenticated`）。
    pub fn unauthenticated() -> Self {
        Self::HttpResponse(AppErr::unauthorized())
    }

    /// 构造标准认证已过期失败（HTTP 401 `authentication_expired`）。
    pub fn authentication_expired() -> Self {
        Self::HttpResponse(
            AppErr::new(
                axum::http::StatusCode::UNAUTHORIZED,
                "authentication has expired",
            )
            .with_code("authentication_expired"),
        )
    }

    /// 构造标准权限不足失败（HTTP 403 `forbidden`）。
    pub fn forbidden() -> Self {
        Self::HttpResponse(AppErr::forbidden())
    }

    /// 构造标准认证服务暂不可用失败（HTTP 503 `authentication_unavailable`，fail-closed）。
    pub fn unavailable() -> Self {
        Self::HttpResponse(AppErr::authentication_unavailable())
    }
}

/// 自定义 JSON-RPC 鉴权提取器（支持静态 Bearer、多客户令牌绑定与数据库凭据鉴权）。
pub trait JsonRpcAuthenticator: Send + Sync {
    fn authenticate<'a>(
        &'a self,
        ctx: &'a AppCtx,
        headers: &'a HeaderMap,
    ) -> JsonRpcFuture<'a, Result<JsonRpcCaller, JsonRpcAuthFailure>>;
}

/// 非 Procedure 自定义分发上下文。
#[derive(Clone)]
pub struct JsonRpcCallCtx {
    pub ctx: AppCtx,
    pub headers: HeaderMap,
    pub caller: Option<JsonRpcCaller>,
    pub method: String,
    pub params: Value,
    /// 请求对象是否显式包含 `params` 字段，用于区分省略 `params` 与显式 `"params": null`。
    pub params_present: bool,
    pub id: Option<JsonRpcId>,
}

impl JsonRpcCallCtx {
    /// 若请求显式包含 `params` 字段则返回 `Some(&self.params)`；省略 `params` 时返回 `None`。
    pub fn raw_params(&self) -> Option<&Value> {
        self.params_present.then_some(&self.params)
    }
}

/// 非 Procedure 自定义分发结论：`NotHandled` 时自动回退到标准 Procedure 注册表。
#[derive(Debug)]
pub enum JsonRpcDispatchResult {
    Handled(Result<Value, JsonRpcError>),
    NotHandled,
}

/// 非 Procedure 自定义方法分发器（如按 `match method` 或动态路由表处理业务 RPC）。
pub trait JsonRpcDispatcher: Send + Sync {
    fn dispatch<'a>(&'a self, call: JsonRpcCallCtx) -> JsonRpcFuture<'a, JsonRpcDispatchResult>;
}

pub(crate) type MethodHandlerFn =
    dyn Fn(JsonRpcCallCtx) -> JsonRpcFuture<'static, Result<Value, JsonRpcError>> + Send + Sync;

pub(crate) type SharedMethodHandler = Arc<MethodHandlerFn>;

pub(crate) enum AuthRejected {
    Http(AppErr),
    Rpc(JsonRpcError),
}

pub(crate) enum PreparedAuth {
    Procedure(PreparedSession),
    Custom { ctx: AppCtx, caller: JsonRpcCaller },
}

pub(crate) struct PreparedSession {
    pub(crate) session: Session,
    meta: CallMeta,
}

impl PreparedSession {
    pub(crate) fn batch_meta(&self, index: Option<usize>) -> CallMeta {
        let mut meta = self.meta.clone();
        if let (Some(idx), Some(base)) = (index, self.meta.idempotency_key.as_deref()) {
            meta.idempotency_key = Some(Arc::from(derive_batch_key(base, idx)));
        }
        meta
    }
}

pub(crate) async fn authenticate(
    state: &JsonRpcState,
    ctx: AppCtx,
    headers: &HeaderMap,
) -> Result<PreparedAuth, AuthRejected> {
    if let Some(authenticator) = &state.authenticator {
        return match authenticator.authenticate(&ctx, headers).await {
            Ok(caller) => Ok(PreparedAuth::Custom { ctx, caller }),
            Err(JsonRpcAuthFailure::HttpResponse(err)) => Err(AuthRejected::Http(err)),
            Err(JsonRpcAuthFailure::RpcError(err)) => Err(AuthRejected::Rpc(err)),
        };
    }
    let dynamic_fmt = state
        .error_formatter
        .is_none()
        .then(|| {
            ctx.state::<kxed_core::SharedErrorFormatter>()
                .map(|formatter| (*formatter).clone())
        })
        .flatten();
    match prepare_session(ctx, headers).await {
        Ok(session) => Ok(PreparedAuth::Procedure(session)),
        Err(error) => Err(AuthRejected::Rpc(into_jsonrpc_error_with(
            &error,
            state.error_formatter.as_ref().or(dynamic_fmt.as_ref()),
            Some(headers),
        ))),
    }
}

async fn prepare_session(ctx: AppCtx, headers: &HeaderMap) -> Result<PreparedSession, AppErr> {
    let client_ip = ctx.client_ip();
    let credential = resolve_bearer_credential(&ctx, headers, "a JSON-RPC").await?;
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

pub(crate) async fn try_dispatch_custom(
    state: &JsonRpcState,
    prepared: &PreparedAuth,
    resolved_method: &str,
    parsed: &ParsedCall,
    headers: &HeaderMap,
) -> Option<Result<Value, JsonRpcError>> {
    let handler = state
        .method_handlers
        .get(resolved_method)
        .or_else(|| state.method_handlers.get(parsed.method.as_str()));
    if handler.is_none() && state.dispatcher.is_none() {
        return None;
    }
    let (ctx, caller) = match prepared {
        PreparedAuth::Procedure(p) => (p.session.ctx().clone(), None),
        PreparedAuth::Custom { ctx, caller } => (ctx.clone(), Some(caller.clone())),
    };
    let call_ctx = JsonRpcCallCtx {
        ctx,
        headers: headers.clone(),
        caller,
        method: resolved_method.to_owned(),
        params_present: parsed.params.is_some(),
        params: parsed.params.clone().unwrap_or(Value::Null),
        id: parsed.id.clone(),
    };
    if let Some(handler) = handler {
        return Some(handler(call_ctx).await);
    }
    if let Some(dispatcher) = &state.dispatcher {
        return match dispatcher.dispatch(call_ctx).await {
            JsonRpcDispatchResult::Handled(result) => Some(result),
            JsonRpcDispatchResult::NotHandled => None,
        };
    }
    None
}
