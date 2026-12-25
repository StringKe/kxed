//! `kxed` 框架契约内核，承载配置系统、Plugin 生命周期与健康状态、请求流水线、认证授权、审计、密码学基元与通用错误契约。

#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod audit;
pub mod auth;
mod capability;
mod cbor;
pub mod clock;
pub mod command;
mod config;
pub mod crypto;
mod ctx;
#[cfg(test)]
mod ctx_tests;
pub mod database;
pub mod debug_trace;
pub mod event_bus;
mod execution;
pub mod fs_watch;
mod handler;
pub mod http;
mod http_limit;
mod kind;
pub mod plugin;
mod push_error;
pub mod push_spi;
pub mod report;
pub mod request;
pub mod server_version;
pub mod stream_guard;
#[doc(hidden)]
pub mod sync;
#[cfg(any(test, feature = "testing"))]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
mod topology;
pub mod trace;
mod transport;
mod wire;
mod wire_shape;

pub use capability::{ProcessCapabilities, ProcessRole};
/// capability 与 plugin 不必另加 `http` 依赖就能构造 [`AppErr`]。
pub use http::StatusCode;
pub use http::ws::Utf8Bytes;
pub use http_limit::{HttpBodyLimit, HttpHandlerTimeout};
pub use push_error::PushError;
pub use topology::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
pub use trace::TraceContext;
#[doc(hidden)]
pub use transport::slow_poll::{
    DEFAULT_SLOW_POLL_THRESHOLD, HandlerSite, SLOW_POLL_METRIC, observe as observe_poll,
    set_slow_poll_threshold, slow_poll_threshold, timed as timed_poll,
};

#[doc(hidden)]
pub use config::ConfigCheckOutcome;
#[doc(hidden)]
pub use config::ConfigLayout;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use config::credentials_fuzz_entry;
pub use config::{
    ConfigError, ConfigLoader, ConfigRepository, ConfigSection, ConfigSources, EnvironmentOrigin,
    ExposeSecret, Secret, SecretString, SectionCheck, check_registered_sections, check_sections,
    config_schema_error, section_checks, unregistered_owner_sections,
};
#[doc(hidden)]
pub use config::{CredentialsFile, MAX_CREDENTIALS_BYTES};
#[doc(hidden)]
pub use execution::{ExecutionOrigin, execution_origin, within_execution_origin};
pub use garde;
#[doc(hidden)]
pub use garde as __garde;
#[doc(hidden)]
pub use handler::AfterWork;
pub use handler::{
    Accepts, AfterSideEffect, AppCtx, AppCtxAccess, AppErr, AppErrCode, AppErrOrigin,
    Authenticated, CUSTOM_RULE, CallFailure, CallRetry, ErrorBody, ErrorFormatCtx, ErrorFormatter,
    ErrorSurface, FailureBody, FailureClass, FieldViolation, Form, Guard, IdempotencyKeyHeader,
    Json, OperationId, Path, Query, Retried, SharedErrorFormatter, SideEffectFailure,
    VALIDATION_FAILED, ValidationMessages, ViolationBody, apply_http_error_formatter,
    apply_scoped_http_error_formatter, call_failure_error_of, call_failure_status,
    resolve_operation_id, validation_message_key,
};
pub use handler::{
    Collection, Cursor, CursorQuery, DEFAULT_PER_PAGE, DeadLetterPage, FilterMatch, FilterOp,
    INVALID_PAGE, MAX_CURSOR_BYTES, MAX_PER_PAGE, PageLinks, PageMeta, PageQuery, SortDirection,
};
pub use handler::{FilePart, FileRule, FormPart, Multipart, MultipartError, detect_mime};
pub use handler::{Valid, ValidationRejection, validation_error};
#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use kind::key_of;
/// trait 与 derive 同名：只依赖 kxed-core 的 plugin 也写 `#[derive(ConfigSection)]` 加 `#[config(owners = [P])]`。
pub use kxed_macros::ConfigSection;
pub use request::{
    ALT_TIMEZONE_HEADER, AllowedOrigins, ClientIp, CurrentTenant, DEFAULT_TIMEZONE, GuardName,
    GuardNameError, Identity, IdentityError, IdentitySet, IdentitySetError,
    MAX_FORWARDED_HEADER_BYTES, MAX_GUARD_NAME_BYTES, MAX_IDENTITY_METADATA_ENTRIES,
    MAX_IDENTITY_METADATA_KEY_BYTES, MAX_IDENTITY_METADATA_VALUE_BYTES, MAX_PATH_RULE_BYTES,
    MAX_REQUEST_GUARDS, MAX_RETURN_PATH_BYTES, PathPrefixTable, PeerAddr, RESERVED_ACTOR_TYPES,
    RawRequestUri, RequestContext, RequestOrigin, RequestScheme, RequestTimezone, TENANT_MISMATCH,
    TENANT_REQUIRED, TIMEZONE_HEADER, TaskIdentity, TenantId, TenantRoute, TenantRouteService,
    TenantSource, TimezoneError, TimezoneOrigin, TrustedForwardedHost, accepts, accepts_html,
    accepts_markdown, accepts_with_scheme, accepts_with_trusted_host, canonical_path,
    decode_non_ascii_path, forwarded_client, forwarded_client_through, is_listed, is_path_rule,
    is_safe, is_same_origin, is_same_origin_with_scheme, is_same_origin_with_trusted_host,
    local_return_path, matches_path_prefix, parse_authority, resolve_forwarded_client,
    source_prefix, tenant_route,
};
#[doc(hidden)]
pub use serde as __serde;
#[doc(hidden)]
pub use serde_json as __serde_json;
#[doc(hidden)]
pub use transport::{
    CaughtPanic, MatchedRouteSlot, READ_DEADLINE_RECHECK, catch_handler_panic,
    catch_handler_panic_sync, install_handler_panic_hook, is_message_too_big, is_peer_departure,
    read_before_deadline, report_matched_route, take_handler_panic_location, within_handler,
    within_handler_future,
};
pub use transport::{
    ChannelParams, CloseReason, ConnectionControl, ConnectionId, ConnectionSink,
    ExtraHttpListeners, HttpDrainSignal, HttpListenerBindPolicy, HttpListenerService,
    ManagementRoutes, RESERVED_HTTP_PATHS, ReadPumpExit, RegisteredHttpListener,
    SharedConnectionControl, Ws, WsFrame, WsGetFn, WsHandlerFn, WsRoute, WsRoutes,
    catch_route_conflict, claims_reserved_http_path, is_reserved_http_path,
};
/// utoipa 的 derive 展开写死 `utoipa::` 路径，prelude 引入它，`derive(ToSchema)` 在只 `use kxed::prelude::*` 时也能解析。
pub use utoipa;
#[doc(hidden)]
pub use utoipa as __utoipa;
pub use wire::{Reject, Uid};
#[doc(hidden)]
pub use wire_shape::{WireShape, WireSurface, fnv1a64, wire_shapes};

/// 只给 capability 的业务载荷解码用，不属于公开 API；应用代码调用 `decode_framework_payload` 会让请求体自报 `TaskIdentity`。
#[doc(hidden)]
pub mod __private {
    pub use crate::cbor::{
        EncodeFailure, decode as decode_cbor, encode_into as encode_cbor_into,
        has_indefinite_bignum,
    };
    pub use crate::handler::{error_body, input_violations};
    pub use crate::request::decode_framework_payload;
}
