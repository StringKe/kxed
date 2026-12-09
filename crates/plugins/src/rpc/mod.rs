//! RPC 协议适配（gRPC / JSON-RPC 2.0 / MCP）与离线客户端代码生成（TypeScript / Java / PHP / Vite 插件）。

#[cfg(any(feature = "rpc-jsonrpc", feature = "rpc-mcp"))]
pub(crate) mod http;

#[cfg(any(feature = "grpc", feature = "rpc-grpc"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "grpc", feature = "rpc-grpc"))))]
pub mod grpc;

#[cfg(feature = "rpc-jsonrpc")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-jsonrpc")))]
pub mod jsonrpc;

#[cfg(feature = "rpc-mcp")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-mcp")))]
pub mod mcp;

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
pub mod codegen;
