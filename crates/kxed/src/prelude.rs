pub use crate::limits::{MAX_TCP_PAYLOAD, MAX_UDP_PAYLOAD};
pub use crate::{
    dispatch, event, on, resident, task, App, AppCtx, AppErr, Authenticated, CallFailure,
    CallRetry, ChildKey, ChildOutcomeOf, ConfigLoader, ConfigRepository, ConfigSection, ConnCtx,
    CronSchedule, Datagram, DeactivateReason, DispatchError, Event, ExposeSecret, FailureClass,
    Guard, GuardName, Handles, Identity, InstanceTrigger, LengthPrefixTcpFramer, MapContext,
    MapReduceTask, MapReport, MapTask, NormalTask, ReduceContext, Reject, RequestContext, Resident,
    ResidentCallError, ResidentCtx, ResidentId, ResidentRef, Router, Running, RuntimeConfig,
    Secret, SecretString, TaskAffinity, TaskContext, TaskHandle, TaskOptions, TaskOutcome,
    TaskService, Tcp, TcpDecoder, TcpFramer, UdpCtx, Uid, Ws, WsExt, WsFrame, WsRoutes,
};
/// 扩展 trait 只引入方法：任何上下文直接调用 `submit`、`emit`、`resident`、`push`，trait 名不进入用户命名空间。
pub use crate::{AppCtxEvents as _, AppCtxPush as _, AppCtxResidents as _, AppCtxTasks as _};
pub use axum::extract::{Json, Path, Query, State};
pub use axum::routing::{delete, get, head, options, patch, post, put, trace};
pub use bytes::{Bytes, BytesMut};
pub use kxed_macros::{Deserialize, Serialize};
pub use metrics;
pub use serde::de::Deserialize;
pub use serde::ser::Serialize;
pub use tokio;
