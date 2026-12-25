//! procedure：`#[query]`、`#[mutation]`、`#[subscription]` 标出的业务函数。REST 路由、`/_rpc`、`/_rpc/ws`、Livecell 与 Tauri 调用同一份函数，授权、校验与错误映射都走 `execute` 这一条流水线，调用方只决定身份从哪里来。

mod auth;
mod bind;
mod call;
pub mod codegen;
pub mod description;
mod descriptor;
mod endpoint;
mod error_code;
mod execute;
mod frame;
mod governance;
mod input;
mod layer;
mod list;
mod metrics;
mod output;
mod placement;
mod probe;
mod recheck;
mod registry;
pub mod schema;
mod task_ref;
mod topic;
mod transport;
mod upload;
pub mod ws;
mod zero;

pub(crate) const API_HEADER: &str = "x-kxed-api";

#[cfg(test)]
mod tests;

pub use crate::error_code;
pub use auth::{
    BearerResolution, CONFIRMATION_HEADER, CallMeta, Caller, Credential, DelegatedCaller,
    DelegatedScope, DelegationLifetimes, IdentityResolution, ProcedureAuthRegistry,
    ProcedureAuthorizer, RecentAuthVerifier, admit_delegated, delegate, idempotency_key,
    precheck_bound, retry_idempotent, verify_recent_auth,
};
pub use bind::{BoundResourceAdapters, ProcedureBind, authorize_bound, authorize_bound_resource};
pub use call::{AppCtxProcedures, SystemCall};
pub use descriptor::{
    Access, Delivery, EventName, EventRegistration, HttpMethod, HttpRoute, LayerUse, Position,
    ProcedureDescriptor, ProcedureKind, SnapshotRead, component, event_name_of, name_root,
    schema_of, with_generics,
};
pub use endpoint::{CallRequest, Capabilities, Connection, Session};
pub use error_code::{
    APP_ERROR, AUTH_PASSWORD_CONFIRMATION_REQUIRED, AUTHENTICATION_EXPIRED,
    AUTHENTICATION_UNAVAILABLE, ErrorCode, FORBIDDEN, INVALID_JSON, NOT_FOUND, RATE_LIMITED,
    RegisteredErrorCode, TRANSPORT_UNSUPPORTED, UNAUTHORIZED, VALIDATION_FAILED, error_codes,
    validate_error_codes,
};
pub use execute::{execute, json_call};

/// 在 metrics recorder 就位后调用，让 procedure 的两个计数 family 带 `# HELP` 与 `# TYPE`。
pub fn describe_metrics() {
    metrics::describe();
}
pub use auth::Origin;
pub use frame::{Frame, encode as encode_frame, frames};
pub use governance::{ProcedureGovernance, ProcedureRisk, expected_version, is_dry_run};
pub use input::{Id, WithId};
pub use kxed_macros::{mutation, query, subscription};
pub use layer::{LayerKey, ProcedureLayer, ProcedureLayers};
pub use list::{
    FilterMatch, FilterOp, FilterRule, FilterValue, ListInput, MAX_FILTER_IN_VALUES,
    MAX_FILTER_RULES, MAX_PER_PAGE, MAX_SEARCH_CHARS, OptionsInput, SortDirection, SortKey,
};
pub use output::{
    OutputShape, PositionedOutput, ProcedureReturn, STREAM_BUFFER, StreamElement, Streamed,
    SubscriptionOutput, WireItem, WireOutput, encode_snapshot,
};
pub use placement::{ProcedurePlacement, RemoteProcedures};
pub use probe::{
    JsonAdmit, JsonValidate, admit_bound, admit_many, admit_unbound, json_validate, validate,
};
pub use recheck::AUTHZ_RECHECK_EVERY;
pub use registry::{
    BUILTIN_PREFIXES, JsonCall, ProcedureRegistration, ProcedureTransportEndpoint, RPC_CLIENT_PATH,
    RPC_PREFIX, RPC_WS_PATH, RpcEndpoint, check_app_route_conflicts, find,
    has_user_external_procedures, matches_public_http, matches_public_http_request,
    matches_public_rpc_or_asset, procedures, public_list, public_rpc_paths, rest_route_infos,
    validate_registry,
};
pub use task_ref::{TaskRef, verify_task_ref};
pub use topic::{
    AppCtxPublish, EventStream, REPLAY_LIMIT, ReliablePush, Replay, SharedReliablePush,
    SharedTopicBus, TOPIC_LAGGED, TopicBus, TopicEvent,
};
pub use transport::{
    CLIENT_SCRIPT, ProcedureCapability, ProcedurePlugin, RpcConfig, RpcDescribeMeta, RpcState,
    document, has_external_transport, placement_conflict, placement_remediation, route_table,
};
#[cfg(feature = "procedure-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "procedure-client")))]
pub use transport::{Placement, RpcRouter};
pub use upload::{
    Begin, UPLOAD_INVALID, UPLOAD_VERIFIER_NOT_REGISTERED, UploadRef, UploadService, UploadTicket,
};

#[doc(hidden)]
pub use crate::procedure;
#[doc(hidden)]
pub use futures_util::future::BoxFuture as __BoxFuture;
#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use kxed_core::{
    AppCtx, AppErr, CallFailure, ConfigCheckOutcome, ConfigError, ConfigSection, SectionCheck,
    SideEffectFailure, command, config_section,
};
#[doc(hidden)]
pub use serde as __serde;
#[doc(hidden)]
pub use serde_json as __serde_json;
#[doc(hidden)]
pub use serde_json::Value as __Value;
#[doc(hidden)]
pub use utoipa;

use futures_util::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// 宏把函数换成同名单元结构并为它实现本 trait；`invoke` 只做记录绑定、`can` 与函数体，入口检查在 `execute`。
#[diagnostic::on_unimplemented(
    message = "`{Self}` 不是已声明的 Procedure（未实现 `Procedure`）",
    label = "在业务函数上标注 `#[query]`、`#[mutation]` 或 `#[subscription]`",
    note = "procedure 宏会生成与函数同名的单元结构体并自动实现 `Procedure`"
)]
pub trait Procedure: Copy + Send + Sync + 'static {
    type Input: Serialize + DeserializeOwned + garde::Validate<Context = ()> + Send + Sync + 'static;
    type Output: OutputShape;

    fn descriptor() -> &'static ProcedureDescriptor;

    #[doc(hidden)]
    fn invoke(
        ctx: &AppCtx,
        input: Self::Input,
        checks: Checks,
    ) -> BoxFuture<'_, Result<Self::Output, AppErr>>;
}

/// 系统身份调用 `internal` procedure 时不判 Policy；代用户调用与其余入口都判。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checks {
    pub policy: bool,
}
