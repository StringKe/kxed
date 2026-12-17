//! `kxed-plugins::rpc` 的 facade 再导出。

#[cfg(feature = "rpc-grpc")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-grpc")))]
pub mod grpc {
    //! `kxed-plugins::rpc::grpc` 的 facade 再导出。

    pub use kxed_plugins::rpc::grpc::GrpcProceduresPlugin;
}

#[cfg(feature = "rpc-jsonrpc")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-jsonrpc")))]
pub mod jsonrpc {
    //! `kxed-plugins::rpc::jsonrpc` 的 facade 再导出。

    pub use kxed_plugins::rpc::jsonrpc::{
        JsonRpcAuthFailure, JsonRpcAuthenticator, JsonRpcCallCtx, JsonRpcCaller,
        JsonRpcDispatchResult, JsonRpcDispatcher, JsonRpcError, JsonRpcFuture, JsonRpcId,
        JsonRpcPlugin, JsonRpcProtocolErrorCtx, JsonRpcProtocolErrorFormatter,
        JsonRpcProtocolErrorKind, JsonRpcRequest, JsonRpcResponse, JsonRpcRouter,
        JsonRpcStrictSingleOptions, APP_ERROR_MAX, APP_ERROR_MIN, DEFAULT_MAX_BATCH_SIZE,
        DEFAULT_MAX_BODY_BYTES, DEFAULT_PATH, DEFAULT_STRICT_MAX_ID_BYTES, INTERNAL_ERROR,
        INVALID_PARAMS, INVALID_REQUEST, JSONRPC_VERSION, METHOD_NOT_FOUND, PARSE_ERROR,
    };
    #[cfg(feature = "http-client")]
    #[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
    pub use kxed_plugins::rpc::jsonrpc::{
        JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient, JsonRpcClientError,
        JsonRpcStrictResponseOptions,
    };
}

#[cfg(feature = "rpc-mcp")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-mcp")))]
pub mod mcp {
    //! `kxed-plugins::rpc::mcp` 的 facade 再导出。

    pub use kxed_plugins::rpc::mcp::{
        McpGovernanceConfig, McpPlugin, ProcedureGovernance, ProcedureRisk, RestrictedMcpAuthError,
        RestrictedMcpAuthenticator, RestrictedMcpConfig, RestrictedMcpIdentity,
        RestrictedMcpRequest, DEFAULT_MAX_EXECUTE_CALLS, DEFAULT_MAX_SEARCH_LIMIT,
        DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES, DEFAULT_RESTRICTED_TIMEOUT, DEFAULT_SEARCH_LIMIT,
        EXECUTE_TOOLS_NAME, SEARCH_TOOLS_NAME,
    };
}

#[cfg(any(
    feature = "rpc-ts",
    feature = "rpc-java",
    feature = "rpc-php",
    feature = "vite",
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "rpc-ts",
        feature = "rpc-java",
        feature = "rpc-php",
        feature = "vite",
    )))
)]
pub mod codegen {
    //! `kxed-plugins::rpc::codegen` 的 facade 再导出。

    #[cfg(feature = "rpc-java")]
    #[cfg_attr(docsrs, doc(cfg(feature = "rpc-java")))]
    pub mod java {
        //! `./app rpc java` 由这个 crate 登记；facade 引用它，命令才随 `rpc-java` feature 编进 binary。

        pub use kxed_plugins::rpc::codegen::java::generate;
    }

    #[cfg(feature = "rpc-php")]
    #[cfg_attr(docsrs, doc(cfg(feature = "rpc-php")))]
    pub mod php {
        //! `./app rpc php` 由这个 crate 登记；facade 引用它，命令才随 `rpc-php` feature 编进 binary。

        pub use kxed_plugins::rpc::codegen::php::generate;
    }

    #[cfg(feature = "rpc-ts")]
    #[cfg_attr(docsrs, doc(cfg(feature = "rpc-ts")))]
    pub mod ts {
        //! `./app rpc ts` 由这个 crate 登记；facade 引用它，命令才随 `rpc-ts` feature 编进 binary。

        pub use kxed_plugins::rpc::codegen::ts::{
            generate, generate_with, RpcInt64Mode, RpcTarget, RpcTsOptions, ERRORS, RUNTIME, WS,
        };
    }

    #[cfg(feature = "vite")]
    #[cfg_attr(docsrs, doc(cfg(feature = "vite")))]
    pub mod vite {
        //! `./app vite plugin` 由这个 crate 登记；facade 引用它，命令才随 `vite` feature 编进 binary。

        pub use kxed_plugins::rpc::codegen::vite::{
            plugin_rev, plugin_source, write_or_check_plugin, PLUGIN_REV, PLUGIN_SOURCE,
        };
    }
}
