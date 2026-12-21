//! 对外 procedure 的传输适配：`POST /_rpc/{name}`、REST 投影路由、`GET /_rpc/_describe`、`GET /_rpc/_client.js`、WebSocket `/_rpc/ws` 与 `./app rpc` 命令。

mod builtins;
#[cfg(feature = "procedure-client")]
mod client;
mod commands;
mod config;
pub mod document;
mod http;
mod plugin;
mod rest;
mod stream;
mod summary;

#[cfg(feature = "procedure-client")]
pub use client::{Placement, RpcRouter};
pub use commands::RpcDescribeMeta;
pub use config::RpcConfig;
pub use http::RpcState;
pub use plugin::{has_external_transport, route_table, ProcedureCapability, ProcedurePlugin};
pub use summary::{placement_conflict, placement_remediation};

/// 页面里的 `$kxed.rpc` 脚本，由 `GET /_rpc/_client.js` 原样返回；源码在 `plugins/rpc-ts/client/src`，由 `vp run bundle` 产出。
pub const CLIENT_SCRIPT: &str = include_str!("../../../assets/procedure/client.js");
