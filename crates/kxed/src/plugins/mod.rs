//! 由 `kxed` facade 重新导出的官方集成，每个 plugin 一个文件。文件里显式列出再导出的名字，plugin crate 新增的公开项要在这里登记后才进入 facade。

#[cfg(feature = "auth")]
#[cfg_attr(docsrs, doc(cfg(feature = "auth")))]
pub mod auth;

#[cfg(feature = "authz")]
#[cfg_attr(docsrs, doc(cfg(feature = "authz")))]
pub mod authz;

#[cfg(feature = "batch-ingest")]
#[cfg_attr(docsrs, doc(cfg(feature = "batch-ingest")))]
pub mod batch_ingest;

#[cfg(feature = "cache")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache")))]
pub mod cache;

#[cfg(feature = "consensus")]
#[cfg_attr(docsrs, doc(cfg(feature = "consensus")))]
pub mod consensus;

#[cfg(feature = "device")]
#[cfg_attr(docsrs, doc(cfg(feature = "device")))]
pub mod device;

#[cfg(feature = "device-lease")]
#[cfg_attr(docsrs, doc(cfg(feature = "device-lease")))]
pub mod device_lease;

#[cfg(feature = "domain-events")]
#[cfg_attr(docsrs, doc(cfg(feature = "domain-events")))]
pub mod domain_events;

#[cfg(feature = "draw")]
#[cfg_attr(docsrs, doc(cfg(feature = "draw")))]
pub mod draw;

#[cfg(feature = "features")]
#[cfg_attr(docsrs, doc(cfg(feature = "features")))]
pub mod features;

#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub mod http_client;

#[cfg(feature = "i18n")]
#[cfg_attr(docsrs, doc(cfg(feature = "i18n")))]
pub mod i18n;

#[cfg(feature = "inspect")]
#[cfg_attr(docsrs, doc(cfg(feature = "inspect")))]
pub mod inspect;

#[cfg(feature = "ip")]
#[cfg_attr(docsrs, doc(cfg(feature = "ip")))]
pub mod ip;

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

#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub mod object_store;

#[cfg(feature = "openapi")]
#[cfg_attr(docsrs, doc(cfg(feature = "openapi")))]
pub mod openapi;

#[cfg(feature = "otp")]
#[cfg_attr(docsrs, doc(cfg(feature = "otp")))]
pub mod otp;

#[cfg(feature = "redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
pub mod redis;

#[cfg(feature = "rollups")]
#[cfg_attr(docsrs, doc(cfg(feature = "rollups")))]
pub mod rollups;

#[cfg(feature = "rpc-grpc")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-grpc")))]
pub mod rpc_grpc;
#[cfg(feature = "rpc-java")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-java")))]
pub mod rpc_java;
#[cfg(feature = "rpc-jsonrpc")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-jsonrpc")))]
pub mod rpc_jsonrpc;
#[cfg(feature = "rpc-mcp")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-mcp")))]
pub mod rpc_mcp;
#[cfg(feature = "rpc-php")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-php")))]
pub mod rpc_php;
#[cfg(feature = "rpc-ts")]
#[cfg_attr(docsrs, doc(cfg(feature = "rpc-ts")))]
pub mod rpc_ts;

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

#[cfg(feature = "vite")]
#[cfg_attr(docsrs, doc(cfg(feature = "vite")))]
pub mod vite;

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
