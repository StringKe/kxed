//! 由 `kxed` facade 重新导出的官方集成，每个 plugin 一个文件。文件里显式列出再导出的名字，plugin crate 新增的公开项要在这里登记后才进入 facade。

#[cfg(feature = "analytics")]
pub mod analytics;

#[cfg(feature = "auth")]
pub mod auth;

#[cfg(feature = "aws-sigv4")]
pub mod aws_sigv4;

#[cfg(feature = "batch-ingest")]
pub mod batch_ingest;

#[cfg(feature = "cache")]
pub mod cache;

#[cfg(any(feature = "client-meta-ip", feature = "client-meta-device"))]
pub mod client_meta;

#[cfg(feature = "consensus")]
pub mod consensus;

#[cfg(feature = "debug-bar")]
pub mod debug_bar;

#[cfg(feature = "delivery")]
pub mod delivery;

#[cfg(feature = "cloudfront")]
pub mod cloudfront;

#[cfg(feature = "dns")]
pub mod dns;

#[cfg(feature = "domain-events")]
pub mod domain_events;

#[cfg(feature = "http-client")]
pub mod http_client;

#[cfg(feature = "i18n")]
pub mod i18n;

#[cfg(feature = "identity")]
pub mod identity;

#[cfg(feature = "inspect")]
pub mod inspect;

#[cfg(feature = "ledger")]
pub mod ledger;

#[cfg(feature = "reliable-push")]
pub mod reliable_push;

#[cfg(feature = "livecell")]
pub mod livecell;

#[cfg(feature = "mail")]
pub mod mail;

#[cfg(feature = "mesh")]
pub mod mesh;

#[cfg(feature = "notify")]
pub mod notify;

#[cfg(feature = "nsh")]
pub mod nsh;

#[cfg(feature = "object-store")]
pub mod object_store;

#[cfg(feature = "openapi")]
pub mod openapi;

#[cfg(feature = "outbox")]
pub mod outbox;

#[cfg(feature = "redis")]
pub mod redis;

#[cfg(feature = "rollups")]
pub mod rollups;

#[cfg(any(
    feature = "rpc-grpc",
    feature = "rpc-java",
    feature = "rpc-jsonrpc",
    feature = "rpc-mcp",
    feature = "rpc-php",
    feature = "rpc-ts",
    feature = "vite",
))]
pub mod rpc;

#[cfg(feature = "search")]
pub mod search;

#[cfg(feature = "security")]
pub mod security;

#[cfg(feature = "session")]
pub mod session;

#[cfg(feature = "settings")]
pub mod settings;

#[cfg(feature = "spreadsheet")]
pub mod spreadsheet;

#[cfg(feature = "site-mount")]
pub mod site_mount;

#[cfg(feature = "state-machine")]
pub mod state_machine;

#[cfg(feature = "templates")]
pub mod templates;

#[cfg(feature = "web-ssr")]
pub mod web_ssr;

#[cfg(feature = "webhook")]
pub mod webhook;

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub mod seaorm;
