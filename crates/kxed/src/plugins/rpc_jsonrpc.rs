//! `kxed-plugins::rpc_jsonrpc` 的 facade 再导出。

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub use kxed_plugins::rpc_jsonrpc::{
    JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient, JsonRpcClientError,
};
pub use kxed_plugins::rpc_jsonrpc::{
    JsonRpcError, JsonRpcId, JsonRpcPlugin, JsonRpcRequest, JsonRpcResponse, APP_ERROR_MAX,
    APP_ERROR_MIN, DEFAULT_MAX_BATCH_SIZE, DEFAULT_MAX_BODY_BYTES, DEFAULT_PATH, INTERNAL_ERROR,
    INVALID_PARAMS, INVALID_REQUEST, JSONRPC_VERSION, METHOD_NOT_FOUND, PARSE_ERROR,
};
