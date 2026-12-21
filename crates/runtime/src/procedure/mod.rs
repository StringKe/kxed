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
    admit_delegated, delegate, idempotency_key, precheck_bound, retry_idempotent,
    verify_recent_auth, BearerResolution, CallMeta, Caller, Credential, DelegatedCaller,
    DelegatedScope, DelegationLifetimes, IdentityResolution, ProcedureAuthRegistry,
    ProcedureAuthorizer, RecentAuthVerifier, CONFIRMATION_HEADER,
};
pub use bind::{authorize_bound, authorize_bound_resource, BoundResourceAdapters, ProcedureBind};
pub use call::{AppCtxProcedures, SystemCall};
pub use descriptor::{
    component, event_name_of, name_root, schema_of, with_generics, Access, Delivery, EventName,
    EventRegistration, HttpMethod, HttpRoute, LayerUse, Position, ProcedureDescriptor,
    ProcedureKind, SnapshotRead,
};
pub use endpoint::{CallRequest, Capabilities, Connection, Session};
pub use error_code::{
    error_codes, validate_error_codes, ErrorCode, RegisteredErrorCode, APP_ERROR,
    AUTHENTICATION_EXPIRED, AUTHENTICATION_UNAVAILABLE, AUTH_PASSWORD_CONFIRMATION_REQUIRED,
    FORBIDDEN, INVALID_JSON, NOT_FOUND, RATE_LIMITED, TRANSPORT_UNSUPPORTED, UNAUTHORIZED,
    VALIDATION_FAILED,
};
pub use execute::{execute, json_call};

/// 在 metrics recorder 就位后调用，让 procedure 的两个计数 family 带 `# HELP` 与 `# TYPE`。
pub fn describe_metrics() {
    metrics::describe();
}
pub use auth::Origin;
pub use frame::{encode as encode_frame, frames, Frame};
pub use governance::{expected_version, is_dry_run, ProcedureGovernance, ProcedureRisk};
pub use input::{Id, WithId};
pub use kxed_macros::{mutation, query, subscription};
pub use layer::{LayerKey, ProcedureLayer, ProcedureLayers};
pub use list::{
    FilterMatch, FilterOp, FilterRule, FilterValue, ListInput, OptionsInput, SortDirection,
    SortKey, MAX_FILTER_IN_VALUES, MAX_FILTER_RULES, MAX_PER_PAGE, MAX_SEARCH_CHARS,
};
pub use output::{
    encode_snapshot, OutputShape, PositionedOutput, ProcedureReturn, StreamElement, Streamed,
    SubscriptionOutput, WireItem, WireOutput, STREAM_BUFFER,
};
pub use placement::{ProcedurePlacement, RemoteProcedures};
pub use probe::{
    admit_bound, admit_many, admit_unbound, json_validate, validate, JsonAdmit, JsonValidate,
};
pub use recheck::AUTHZ_RECHECK_EVERY;
pub use registry::{
    check_app_route_conflicts, find, has_user_external_procedures, matches_public_http,
    matches_public_http_request, matches_public_rpc_or_asset, procedures, public_list,
    public_rpc_paths, rest_route_infos, validate_registry, JsonCall, ProcedureRegistration,
    ProcedureTransportEndpoint, RpcEndpoint, BUILTIN_PREFIXES, RPC_CLIENT_PATH, RPC_PREFIX,
    RPC_WS_PATH,
};
pub use task_ref::{verify_task_ref, TaskRef};
pub use topic::{
    AppCtxPublish, EventStream, ReliablePush, Replay, SharedReliablePush, SharedTopicBus, TopicBus,
    TopicEvent, REPLAY_LIMIT, TOPIC_LAGGED,
};
pub use transport::{
    document, has_external_transport, placement_conflict, placement_remediation, route_table,
    ProcedureCapability, ProcedurePlugin, RpcConfig, RpcDescribeMeta, RpcState, CLIENT_SCRIPT,
};
#[cfg(feature = "procedure-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "procedure-client")))]
pub use transport::{Placement, RpcRouter};
pub use upload::{
    Begin, UploadRef, UploadService, UploadTicket, UPLOAD_INVALID, UPLOAD_VERIFIER_NOT_REGISTERED,
};

#[doc(hidden)]
pub use crate::procedure;
#[doc(hidden)]
pub use futures_util::future::BoxFuture as __BoxFuture;
#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use kxed_core::{
    command, config_section, AppCtx, AppErr, CallFailure, ConfigCheckOutcome, ConfigError,
    ConfigSection, SectionCheck, SideEffectFailure,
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
use serde::de::DeserializeOwned;
use serde::Serialize;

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
