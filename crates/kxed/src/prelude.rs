//! 写 handler、Task、Resident 与监听服务时常用的名字。其余公开名字按主题在 `kxed::task`、`kxed::event`、`kxed::resident`、`kxed::config`、`kxed::http`、`kxed::net` 等模块里，上限常量在 `kxed::limits`。

// `Table`、`Record`、`Cell` 留在 `kxed::command`：这组通用名字进 prelude 会与 `sea_orm_migration::prelude::*` 的 `Table` 撞名。
pub use crate::auth::{
    AccessPrincipal, AccessResource, ActionSet, AuthContext, Authorizer, AuthzDecision, AuthzError,
    FilterPlan, PrincipalUid, RouteAuthDecl,
};
pub use crate::command::{Command, Output, usage_error};
pub use crate::config::{ConfigLoader, ConfigSection};
pub use crate::crypto::{
    Cookie, Cookies, VerifiedWebhook, WebhookScheme, WebhookSource, require_signature,
};
pub use crate::dispatch::DispatchError;
pub use crate::error::SideEffectFailure;
pub use crate::http::{delete, get, head, options, patch, post, put};
// 原始的 `Ws` 与 `WsFrame` 只在自定义协议里用，留在 `kxed::net`；`Socket` 是 relay 通道。
pub use crate::net::{CloseReason, Conn, Msg, Socket, Topic};
#[cfg(feature = "auth")]
pub use crate::plugins::auth::AppCtxAuth as _;
#[cfg(feature = "batch-ingest")]
pub use crate::plugins::batch_ingest::AppCtxBatchIngest as _;
#[cfg(feature = "cache")]
pub use crate::plugins::cache::AppCtxCache as _;
#[cfg(feature = "client-meta-device")]
pub use crate::plugins::client_meta::AppCtxDevice as _;
#[cfg(feature = "client-meta-ip")]
pub use crate::plugins::client_meta::AppCtxIp as _;
#[cfg(feature = "delivery")]
pub use crate::plugins::delivery::AppCtxDelivery as _;
#[cfg(feature = "domain-events")]
pub use crate::plugins::domain_events::AppCtxDomainEvents as _;
#[cfg(feature = "http-client")]
pub use crate::plugins::http_client::AppCtxHttp as _;
#[cfg(feature = "i18n")]
pub use crate::plugins::i18n::AppCtxI18n as _;
#[cfg(feature = "ledger")]
pub use crate::plugins::ledger::AppCtxLedger as _;
#[cfg(feature = "livecell")]
pub use crate::plugins::livecell::AppCtxLivecell as _;
#[cfg(feature = "mail")]
pub use crate::plugins::mail::AppCtxMail as _;
#[cfg(feature = "notify")]
pub use crate::plugins::notify::AppCtxNotify as _;
#[cfg(feature = "nsh")]
pub use crate::plugins::nsh::AppCtxNsh as _;
#[cfg(feature = "object-store")]
pub use crate::plugins::object_store::AppCtxObjectStore as _;
#[cfg(feature = "object-store")]
pub use crate::plugins::object_store::FilePartStore as _;
#[cfg(feature = "redis")]
pub use crate::plugins::redis::AppCtxRedis as _;
#[cfg(feature = "rollups")]
pub use crate::plugins::rollups::AppCtxRollups as _;
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub use crate::plugins::seaorm::AppCtxDatabase as _;
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub use crate::plugins::seaorm::AppCtxList as _;
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub use crate::plugins::seaorm::Found;
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub use crate::plugins::seaorm::PaginateJson as _;
#[cfg(feature = "search")]
pub use crate::plugins::search::AppCtxSearch as _;
#[cfg(feature = "security")]
pub use crate::plugins::security::AppCtxRateLimiter as _;
#[cfg(feature = "session")]
pub use crate::plugins::session::AppCtxSession as _;
#[cfg(feature = "settings")]
pub use crate::plugins::settings::{AppCtxFeatures as _, AppCtxSettings as _};
#[cfg(feature = "site-mount")]
pub use crate::plugins::site_mount::AppCtxSiteMount as _;
#[cfg(feature = "state-machine")]
pub use crate::plugins::state_machine::AppCtxStateMachine as _;
#[cfg(feature = "templates")]
pub use crate::plugins::templates::AppCtxTemplates as _;
pub use crate::procedure::{
    FilterMatch, FilterOp, FilterRule, Id, ListInput, OptionsInput, Streamed, TaskRef, UploadRef,
    WithId, error_code,
};
pub use crate::report::{ErrorEvent, ErrorReporter};
pub use crate::resident::{Handles, Resident, ResidentCtx};
#[cfg(feature = "task-sql")]
pub use crate::task::storage::BeginWrite as _;
pub use crate::task::{CronMisfire, CronOverlap, CronSchedule, NormalTask, TaskCtx, TaskFailure};
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub use crate::tenant::TenantScoped as _;
pub use crate::tenant::{CurrentTenant, tenant_route};
pub use crate::{App, AppCtx, AppErr};
/// 扩展 trait 只引入方法：任何上下文直接调用 `state`、`config`、`submit`、`emit`、`resident`、`push`、`crypto`、`signer`，连接上 `begin_write`，错误上 `class()`，`Result` 上 `after_side_effect()`，secret 上 `expose_secret()`，trait 名不进入用户命名空间。
pub use crate::{
    CallFailure as _, app::AppCtxAccess as _, config::ExposeSecret as _, crypto::AppCtxCrypto as _,
    error::AfterSideEffect as _, event::AppCtxEvent as _, net::WsExt as _,
    presence::AppCtxPresence as _, presence::AppCtxPush as _, procedure::AppCtxProcedures as _,
    procedure::AppCtxPublish as _, resident::AppCtxResidents as _, task::AppCtxTasks as _,
};
pub use ::tokio;
pub use bytes::Bytes;
pub use kxed_core::http::StatusCode;
pub use kxed_core::{
    ClientIp, Collection, CursorQuery, Form, Json, PageQuery, Path, PeerAddr, Query, RawRequestUri,
    RequestOrigin, RequestScheme,
};
pub use kxed_web_site::{
    AppCtxSite as _, HostCaptures, SiteAuthPolicy, SiteCsrfPolicy, SiteLocalePolicy, SitePolicy,
    SiteSameSite, SiteSecurityPolicy, SiteSessionCookieOverride, SiteSessionPolicy,
    SiteTemplatePolicy,
};
// 只引入属性宏：经 `crate::task` 引入会把同名能力模块一起带进用户命名空间。
pub use kxed_macros::{CallFailure, Deserialize, Serialize, Validate};
pub use kxed_macros::{
    dispatch, event, handles, mutation, on, query, resident, subscription, task,
};
// 输入与输出类型写 `derive(ToSchema)`：utoipa 的展开写死 `utoipa::` 路径，只 `use kxed::prelude::*` 时也要能解析。
pub use kxed_core::utoipa;
pub use kxed_core::utoipa::ToSchema;
pub use serde::de::Deserialize;
pub use serde::ser::Serialize;
