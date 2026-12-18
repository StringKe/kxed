#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(
    feature = "auth",
    feature = "cache-http",
    feature = "client-meta-device",
    feature = "http-client",
    feature = "i18n",
    feature = "mail",
    feature = "object-store",
    feature = "redis",
    feature = "rpc-jsonrpc",
    feature = "rpc-mcp",
    feature = "rpc-ts",
    feature = "seaorm",
    feature = "state-machine",
    feature = "web-ssr"
))]
macro_rules! value_builders {
    ($($(#[$attr:meta])* $name:ident($($arg:ident: $ty:ty)?) => $field:ident = $value:expr;)+) => {
        $(
            $(#[$attr])*
            pub fn $name(mut self $(, $arg: $ty)?) -> Self {
                self.$field = $value;
                self
            }
        )+
    };
}

#[cfg(any(feature = "auth", feature = "session"))]
mod announce;
#[cfg(any(feature = "auth-oauth", feature = "notify-webpush"))]
mod p256_key;
#[cfg(any(
    feature = "auth-oauth",
    feature = "reliable-push",
    feature = "seaorm",
    feature = "webhook"
))]
mod sql_identifier;
#[cfg(any(
    feature = "domain-events",
    feature = "notify",
    feature = "http-client",
    feature = "mesh",
    feature = "redis"
))]
mod trace_summary;
#[cfg(any(
    feature = "auth",
    feature = "cache",
    feature = "inspect",
    feature = "livecell",
    feature = "redis",
    feature = "security",
    feature = "session",
    feature = "templates"
))]
pub(crate) use kxed_core::sync::std_locks as sync;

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
#[cfg(any(feature = "rpc-jsonrpc", feature = "rpc-mcp"))]
#[path = "cache/idempotency_key.rs"]
mod idempotency_key;
#[cfg(feature = "inspect")]
#[cfg_attr(docsrs, doc(cfg(feature = "inspect")))]
pub mod inspect;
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
#[cfg(any(
    feature = "outbox",
    feature = "notify",
    feature = "domain-events",
    feature = "webhook",
    feature = "search"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "outbox",
        feature = "notify",
        feature = "domain-events",
        feature = "webhook",
        feature = "search"
    )))
)]
pub mod outbox;
#[cfg(feature = "redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "redis")))]
pub mod redis;
#[cfg(feature = "reliable-push")]
#[cfg_attr(docsrs, doc(cfg(feature = "reliable-push")))]
pub mod reliable_push;
#[cfg(feature = "rollups")]
#[cfg_attr(docsrs, doc(cfg(feature = "rollups")))]
pub mod rollups;
#[cfg(any(
    feature = "grpc",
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
        feature = "grpc",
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
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
pub mod seaorm;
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

#[cfg(test)]
pub(crate) mod proptest_support;
