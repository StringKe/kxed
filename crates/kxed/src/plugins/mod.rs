//! 由 `kxed` facade 重新导出的官方集成，每个 plugin 一个文件。文件里显式列出再导出的名字，plugin crate 新增的公开项要在这里登记后才进入 facade。

#[cfg(feature = "analytics")]
#[cfg_attr(docsrs, doc(cfg(feature = "analytics")))]
pub mod analytics;

#[cfg(feature = "auth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth")))]
pub mod auth;

#[cfg(feature = "batch-ingest")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest")))]
pub mod batch_ingest;

#[cfg(feature = "cache")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache")))]
pub mod cache;

#[cfg(any(feature = "client-meta-ip", feature = "client-meta-device"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "client-meta-ip", feature = "client-meta-device")))
)]
pub mod client_meta;

#[cfg(feature = "consensus")]
#[cfg_attr(docsrs, doc(cfg(feature = "consensus")))]
pub mod consensus;

#[cfg(feature = "debug-bar")]
#[cfg_attr(docsrs, doc(cfg(feature = "debug-bar")))]
pub mod debug_bar;

#[cfg(feature = "delivery")]
#[cfg_attr(docsrs, doc(cfg(feature = "delivery")))]
pub mod delivery;

#[cfg(feature = "domain-events")]
#[cfg_attr(docsrs, doc(cfg(feature = "domain-events")))]
pub mod domain_events;

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub mod http_client;

#[cfg(feature = "i18n")]
#[cfg_attr(docsrs, doc(cfg(feature = "i18n")))]
pub mod i18n;

#[cfg(feature = "inspect")]
#[cfg_attr(docsrs, doc(cfg(feature = "inspect")))]
pub mod inspect;

#[cfg(feature = "ledger")]
#[cfg_attr(docsrs, doc(cfg(feature = "ledger")))]
pub mod ledger;

#[cfg(feature = "reliable-push")]
#[cfg_attr(docsrs, doc(cfg(feature = "reliable-push")))]
pub mod reliable_push;

#[cfg(feature = "livecell")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell")))]
pub mod livecell;

#[cfg(feature = "mail")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail")))]
pub mod mail;

#[cfg(feature = "mesh")]
#[cfg_attr(docsrs, doc(cfg(feature = "mesh")))]
pub mod mesh;

#[cfg(feature = "notify")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify")))]
pub mod notify;

#[cfg(feature = "nsh")]
#[cfg_attr(docsrs, doc(cfg(feature = "nsh")))]
pub mod nsh;

#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub mod object_store;

#[cfg(feature = "openapi")]
#[cfg_attr(docsrs, doc(cfg(feature = "openapi")))]
pub mod openapi;

#[cfg(feature = "outbox")]
#[cfg_attr(docsrs, doc(cfg(feature = "outbox")))]
pub mod outbox;

#[cfg(feature = "redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
pub mod redis;

#[cfg(feature = "rollups")]
#[cfg_attr(docsrs, doc(cfg(feature = "rollups")))]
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
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "rpc-grpc",
        feature = "rpc-java",
        feature = "rpc-jsonrpc",
        feature = "rpc-mcp",
        feature = "rpc-php",
        feature = "rpc-ts",
        feature = "vite",
    )))
)]
pub mod rpc;

#[cfg(feature = "search")]
#[cfg_attr(docsrs, doc(cfg(feature = "search")))]
pub mod search;

#[cfg(feature = "security")]
#[cfg_attr(docsrs, doc(cfg(feature = "security")))]
pub mod security;

#[cfg(feature = "session")]
#[cfg_attr(docsrs, doc(cfg(feature = "session")))]
pub mod session;

#[cfg(feature = "settings")]
#[cfg_attr(docsrs, doc(cfg(feature = "settings")))]
pub mod settings;

#[cfg(feature = "spreadsheet")]
#[cfg_attr(docsrs, doc(cfg(feature = "spreadsheet")))]
pub mod spreadsheet;

#[cfg(feature = "state-machine")]
#[cfg_attr(docsrs, doc(cfg(feature = "state-machine")))]
pub mod state_machine;

#[cfg(feature = "templates")]
#[cfg_attr(docsrs, doc(cfg(feature = "templates")))]
pub mod templates;

#[cfg(feature = "web-ssr")]
#[cfg_attr(docsrs, doc(cfg(feature = "web-ssr")))]
pub mod web_ssr;

#[cfg(feature = "webhook")]
#[cfg_attr(docsrs, doc(cfg(feature = "webhook")))]
pub mod webhook;

#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "seaorm-postgres",
        feature = "seaorm-mysql",
        feature = "seaorm-sqlite"
    )))
)]
pub mod seaorm;
