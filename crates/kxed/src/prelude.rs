//! 写 handler、Task、Resident 与监听服务时常用的名字。Fabric 内部类型、宏展开入口与运维设置不在这里，
//! 需要时从 `kxed::task`、`kxed::event`、`kxed::resident` 分组模块、`kxed::` 根路径或 `kxed::limits` 引入。

pub use crate::{
    App, AppCtx, AppErr, BroadcastError, ChildKey, ChildOutcomeOf, ConfigLoader, ConfigSection,
    CronMisfire, CronOverlap, CronSchedule, DispatchError, EmitDurableError, Event, Handles,
    Identity, MapCtx, MapReduceTask, MapTask, NormalTask, PushError, ReduceCtx, Reject, Resident,
    ResidentCallError, ResidentCtx, ResidentId, ResidentRef, Router, Running, RuntimeConfig,
    TaskCtx, TaskOptions, TaskOutcome, Tcp, TcpService, Udp, UdpService, Uid, Ws, WsExt, WsFrame,
};
/// 扩展 trait 只引入方法：任何上下文直接调用 `submit`、`emit`、`resident`、`push`，错误上 `class()`，
/// secret 上 `expose_secret()`，trait 名不进入用户命名空间。
pub use crate::{
    AppCtxDurableEvents as _, AppCtxEvents as _, AppCtxPresence as _, AppCtxPush as _,
    AppCtxResidents as _, AppCtxTasks as _, CallFailure as _, ExposeSecret as _,
};
pub use ::tokio;
pub use axum::extract::{Json, Path, Query, State};
pub use axum::http::StatusCode;
pub use axum::routing::{delete, get, head, options, patch, post, put};
pub use bytes::Bytes;
// 只引入属性宏：经 `crate::task` 引入会把同名能力模块一起带进用户命名空间。
pub use kxed_macros::{dispatch, event, handles, on, resident, task};
pub use kxed_macros::{CallFailure, Deserialize, Serialize};
pub use serde::de::Deserialize;
pub use serde::ser::Serialize;
