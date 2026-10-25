//! kxed facade 与官方 plugin 共用的 framework kernel。
//! 负责配置、进程能力、plugin SPI、lifecycle、health、task ownership，
//! 以及 handler 上下文、错误类型与 WebSocket transport 合同。

#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod access;
pub mod audit;
mod capability;
mod cbor;
pub mod clock;
pub mod command;
mod config;
pub mod crypto;
mod ctx;
#[cfg(test)]
mod ctx_tests;
mod execution;
mod handler;
mod http_limit;
mod kind;
pub mod plugin;
mod push_error;
pub mod push_spi;
pub mod report;
mod request;
#[cfg(any(test, feature = "testing"))]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
mod topology;
pub mod trace;
mod transport;
mod wire;
mod wire_shape;

/// capability 与 plugin 不必另加 `http` 依赖就能构造 [`AppErr`]。
pub use axum::http::StatusCode;
pub use capability::ProcessCapabilities;
pub use http_limit::HttpBodyLimit;
pub use push_error::PushError;
pub use topology::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
pub use trace::TraceContext;
#[doc(hidden)]
pub use transport::slow_poll::{
    observe as observe_poll, set_slow_poll_threshold, slow_poll_threshold, timed as timed_poll,
    DEFAULT_SLOW_POLL_THRESHOLD, SLOW_POLL_METRIC,
};

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use config::credentials_fuzz_entry;
#[doc(hidden)]
pub use config::ConfigCheckOutcome;
pub use config::{
    check_registered_sections, check_sections, config_schema_error, section_checks,
    unregistered_owner_sections, ConfigError, ConfigLoader, ConfigRepository, ConfigSection,
    ConfigSources, EnvironmentOrigin, ExposeSecret, Secret, SecretString, SectionCheck,
};
#[doc(hidden)]
pub use config::{CredentialsFile, MAX_CREDENTIALS_BYTES};
#[doc(hidden)]
pub use execution::{execution_origin, within_execution_origin, ExecutionOrigin};
#[cfg(feature = "validate")]
#[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
pub use garde;
/// SeaORM 错误分类：`DbErr` 经 `From<DbErr> for AppErr` 直接 `?`，[`database::ErrorCause`] 给日志用。
#[cfg(feature = "sea-orm")]
#[cfg_attr(docsrs, doc(cfg(feature = "sea-orm")))]
pub use handler::database;
pub use handler::{
    call_failure_error_of, call_failure_status, validation_message_key, Accepts, AfterSideEffect,
    AppCtx, AppCtxAccess, AppErr, AppErrCode, AppErrOrigin, Authenticated, CallFailure, CallRetry,
    FailureClass, FieldViolation, Form, Guard, IdempotencyKeyHeader, Json, Path, Query, Retried,
    SideEffectFailure, ValidationMessages, CUSTOM_RULE, VALIDATION_FAILED,
};
#[cfg(feature = "multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
pub use handler::{detect_mime, FilePart, FileRule, FormPart, Multipart};
#[cfg(feature = "validate")]
#[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
pub use handler::{validation_error, Valid, ValidationRejection};
#[doc(hidden)]
pub use handler::{AfterResponse, AfterWork};
pub use handler::{
    Collection, Cursor, CursorQuery, PageLinks, PageMeta, PageQuery, DEFAULT_PER_PAGE,
    INVALID_PAGE, MAX_CURSOR_BYTES, MAX_PER_PAGE,
};
#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use kind::key_of;
/// trait 与 derive 同名：只依赖 kxed-core 的 plugin 也写 `#[derive(ConfigSection)]` 加 `#[config(owners = [P])]`。
pub use kxed_macros::ConfigSection;
pub use request::{
    accepts_html, canonical_path, forwarded_client, forwarded_client_through, is_path_rule,
    local_return_path, source_prefix, tenant_route, ClientIp, CurrentTenant, DeadlineSetCookie,
    GuardName, GuardNameError, Identity, IdentityError, IdentitySet, IdentitySetError,
    PathPrefixTable, RequestContext, TaskIdentity, TenantId, TenantRoute, TenantRouteService,
    TenantSource, MAX_FORWARDED_HEADER_BYTES, MAX_GUARD_NAME_BYTES, MAX_IDENTITY_METADATA_ENTRIES,
    MAX_IDENTITY_METADATA_KEY_BYTES, MAX_IDENTITY_METADATA_VALUE_BYTES, MAX_PATH_RULE_BYTES,
    MAX_REQUEST_GUARDS, MAX_RETURN_PATH_BYTES, RESERVED_ACTOR_TYPES, TENANT_MISMATCH,
    TENANT_REQUIRED,
};
#[doc(hidden)]
pub use serde as __serde;
#[doc(hidden)]
pub use serde_json as __serde_json;
#[doc(hidden)]
pub use transport::rule_outcome;
pub use transport::{
    authorize_channel, catch_route_conflict, claims_reserved_http_path, is_reserved_http_path,
    ChannelAuthorizer, ChannelCtx, ChannelParams, CloseReason, ConnectionControl, ConnectionId,
    ConnectionSink, HttpDrainSignal, ManagementRoutes, ReadPumpExit, SharedChannelAuthorizer,
    SharedConnectionControl, Ws, WsFrame, WsGetFn, WsHandlerFn, WsRoute, WsRoutes,
    RESERVED_HTTP_PATHS,
};
#[doc(hidden)]
pub use transport::{
    catch_handler_panic, catch_handler_panic_sync, install_handler_panic_hook, is_message_too_big,
    is_peer_departure, read_before_deadline, take_handler_panic_location, within_handler,
    within_handler_future, CaughtPanic, READ_DEADLINE_RECHECK,
};
pub use wire::{Reject, Uid};
#[doc(hidden)]
pub use wire_shape::{fnv1a64, wire_shapes, WireShape, WireSurface};

/// 只给 capability 的业务载荷解码用，不属于公开 API；应用代码调用 `decode_framework_payload` 会让请求体自报 `TaskIdentity`。
#[doc(hidden)]
pub mod __private {
    pub use crate::cbor::has_indefinite_bignum;
    pub use crate::request::decode_framework_payload;
}
