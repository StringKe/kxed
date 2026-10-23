//! 写 handler、Task、Resident 与监听服务时常用的名字。其余公开名字按主题在 `kxed::task`、`kxed::event`、
//! `kxed::resident`、`kxed::config`、`kxed::http`、`kxed::net` 等模块里，上限常量在 `kxed::limits`。

// `Table`、`Record`、`Cell` 留在 `kxed::command`：这组通用名字进 prelude 会与 `sea_orm_migration::prelude::*` 的 `Table` 撞名。
pub use crate::access::{require_permission, require_role, Decision, Grants, Policy};
pub use crate::command::{usage_error, Command, Output};
pub use crate::config::{ConfigLoader, ConfigSection};
pub use crate::crypto::{
    require_signature, Cookie, Cookies, VerifiedWebhook, WebhookScheme, WebhookSource,
};
pub use crate::dispatch::DispatchError;
pub use crate::error::SideEffectFailure;
pub use crate::http::{delete, get, head, options, patch, post, put};
pub use crate::net::{ChannelCtx, ChannelParams, CloseReason, Ws, WsFrame};
#[cfg(feature = "auth")]
pub use crate::plugins::auth::AppCtxAuth as _;
#[cfg(feature = "authz")]
pub use crate::plugins::authz::AppCtxAuthorization as _;
#[cfg(feature = "cache")]
pub use crate::plugins::cache::AppCtxCache as _;
#[cfg(feature = "features")]
pub use crate::plugins::features::AppCtxFeatures as _;
#[cfg(feature = "http-client")]
pub use crate::plugins::http_client::AppCtxHttp as _;
#[cfg(feature = "i18n")]
pub use crate::plugins::i18n::AppCtxI18n as _;
#[cfg(feature = "livecell")]
pub use crate::plugins::livecell::AppCtxLivecell as _;
#[cfg(feature = "notify")]
pub use crate::plugins::notify::AppCtxNotify as _;
#[cfg(feature = "object-store")]
pub use crate::plugins::object_store::AppCtxObjectStore as _;
#[cfg(all(feature = "object-store", feature = "multipart"))]
pub use crate::plugins::object_store::FilePartStore as _;
#[cfg(feature = "redis")]
pub use crate::plugins::redis::AppCtxRedis as _;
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
pub use crate::plugins::seaorm::PaginateJson as _;
#[cfg(feature = "search")]
pub use crate::plugins::search::AppCtxSearch as _;
#[cfg(feature = "security")]
pub use crate::plugins::security::AppCtxRateLimiter as _;
#[cfg(feature = "session")]
pub use crate::plugins::session::AppCtxSession as _;
#[cfg(feature = "settings")]
pub use crate::plugins::settings::AppCtxSettings as _;
#[cfg(feature = "templates")]
pub use crate::plugins::templates::AppCtxTemplates as _;
pub use crate::report::{ErrorEvent, ErrorReporter};
pub use crate::resident::{Handles, Resident, ResidentCtx};
pub use crate::task::storage::BeginWrite as _;
pub use crate::task::{CronMisfire, CronOverlap, CronSchedule, NormalTask, TaskCtx, TaskFailure};
#[cfg(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
))]
pub use crate::tenant::TenantScoped as _;
pub use crate::tenant::{tenant_route, CurrentTenant};
/// 扩展 trait 只引入方法：任何上下文直接调用 `state`、`config`、`submit`、`emit`、`resident`、`push`、`crypto`、`signer`，连接上 `begin_write`，
/// 错误上 `class()`，`Result` 上 `after_side_effect()`，secret 上 `expose_secret()`，trait 名不进入用户命名空间。
pub use crate::{
    app::AppCtxAccess as _, config::ExposeSecret as _, crypto::AppCtxCrypto as _,
    error::AfterSideEffect as _, event::AppCtxEvent as _, net::WsExt as _,
    presence::AppCtxPresence as _, presence::AppCtxPush as _, resident::AppCtxResidents as _,
    task::AppCtxTasks as _, CallFailure as _,
};
pub use crate::{App, AppCtx, AppErr};
pub use ::tokio;
pub use axum::http::StatusCode;
pub use bytes::Bytes;
pub use kxed_core::{ClientIp, Collection, CursorQuery, Form, Json, PageQuery, Path, Query};
// 只引入属性宏：经 `crate::task` 引入会把同名能力模块一起带进用户命名空间。
pub use kxed_macros::{dispatch, event, handles, on, resident, task};
pub use kxed_macros::{CallFailure, Deserialize, Serialize};
pub use serde::de::Deserialize;
pub use serde::ser::Serialize;
