//! JSON-RPC 2.0 双向桥接：服务端将对外非流式 procedure 导出为 `POST /jsonrpc`，客户端复用 `HttpClient` 调用远端 JSON-RPC 2.0 服务。

#[cfg(feature = "http-client")]
mod client;
mod dispatch;
mod error;
mod events;
mod flexible;
mod idempotency;
mod parse;
mod plugin;
mod protocol;
mod router;
mod state;
mod strict;
mod types;

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub use client::{
    JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient, JsonRpcClientError,
    JsonRpcStrictResponseOptions,
};
pub use events::{JsonRpcEvent, JsonRpcEventHook, JsonRpcEventOutcome};
pub use flexible::{
    JsonRpcAuthFailure, JsonRpcAuthenticator, JsonRpcCallCtx, JsonRpcCaller, JsonRpcDispatchResult,
    JsonRpcDispatcher, JsonRpcFuture,
};
pub use plugin::JsonRpcPlugin;
pub use router::JsonRpcRouter;
pub use strict::{
    DEFAULT_STRICT_MAX_ID_BYTES, JsonRpcProtocolErrorCtx, JsonRpcProtocolErrorFormatter,
    JsonRpcProtocolErrorKind, JsonRpcStrictSingleOptions,
};
pub use types::{
    APP_ERROR_MAX, APP_ERROR_MIN, DEFAULT_MAX_BATCH_SIZE, DEFAULT_MAX_BODY_BYTES, DEFAULT_PATH,
    INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, JSONRPC_VERSION, JsonRpcError, JsonRpcId,
    JsonRpcRequest, JsonRpcResponse, METHOD_NOT_FOUND, PARSE_ERROR,
};
