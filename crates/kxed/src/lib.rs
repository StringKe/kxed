#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

extern crate self as kxed;

mod api;
pub mod app;
mod assembly;
mod connection;
mod context;
mod ctx;
mod events;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
#[cfg(feature = "grpc")]
#[cfg_attr(docsrs, doc(cfg(feature = "grpc")))]
pub mod grpc;
mod jobs;
pub mod limits;
mod log_window;
pub mod logging;
mod mailbox;
pub mod maintenance;
mod outbound;
pub mod plugin;
pub mod plugins;
pub mod prelude;
mod protocol;
mod runtime;
mod serialization;
mod telemetry;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub mod testing;
mod topic;

#[cfg(test)]
mod tests;

pub use axum;
pub use bytes;
pub use metrics;
pub use serde;
pub use serde_json;
pub use tower_http;
pub use tracing;

/// Tokio 原样再导出，`main` 与 `test` 换成自带 `crate = "kxed::tokio"` 的包装：不启动 App 的进程也能直接写 `#[kxed::tokio::main]`；启动 App 的进程写 `#[kxed::main]`。
pub mod tokio {
    pub use ::tokio::*;
    #[doc(hidden)]
    pub use ::tokio::{main as __main, test as __test};
    pub use kxed_macros::{tokio_main as main, tokio_test as test};
}

/// 与 [`http::extract::Valid`] 配套的 garde；它的 derive 展开引用 `::garde`，
/// 写 `#[derive(garde::Validate)]` 的应用要在 Cargo.toml 直接依赖同版本的 `garde`。
#[cfg(feature = "validate")]
#[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
pub use kxed_core::garde;

pub use api::{AppErr, Result};
pub use app::builder::App;
/// 审计操作者：`Actor`、`current_actor`、`within_actor` 与审计列定义。开启 `seaorm-*` 后同一路径换成 SeaORM plugin 的超集模块，
/// 这里的条目原样保留并指向同一个定义，另加属性宏 `#[kxed::audit]`、`soft_delete` 等实体函数；未开时这些附加条目不存在。
#[cfg(not(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
)))]
pub use kxed_core::audit;
pub use kxed_core::{access, crypto, report, AppCtx, CallFailure};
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
pub use kxed_plugin_seaorm::{audit, lock_version, tenant};
/// 可信租户：`CurrentTenant` extractor、`tenant_route` layer 与 `TenantId`。开启 `seaorm-*` 后 `kxed::tenant` 同时是属性宏与 SeaORM plugin 的超集模块：
/// 这里的条目原样保留并指向同一个定义，另加 `TenantScoped` 与 `*_in` 写入函数；未开时这些附加条目不存在，不会指向别的定义。
#[cfg(not(any(
    feature = "seaorm-postgres",
    feature = "seaorm-mysql",
    feature = "seaorm-sqlite"
)))]
pub mod tenant {
    pub use kxed_core::{
        tenant_route, CurrentTenant, TenantId, TenantRoute, TenantRouteService, TenantSource,
        TENANT_MISMATCH, TENANT_REQUIRED,
    };
}

/// `config/**/*.toml`（文件路径即 namespace）、`config/environments/<KXED_ENV>/`、`.env` 与 `KXED__*` 环境变量合成的配置，以及 `./app config check` 的预检报告。
pub mod config {
    pub use crate::app::config_check::{ConfigReport, DeclaredName, NameKind};
    pub use kxed_core::{
        config_schema_error, ConfigError, ConfigLoader, ConfigRepository, ConfigSection,
        ConfigSources, EnvironmentOrigin, ExposeSecret, Secret, SecretString,
    };
}

/// 应用 binary 自带的运维命令：`#[derive(Command)]` 声明参数与路径，`impl Command` 写命令体，结果用 [`Output`](command::Output) 返回，
/// 由框架按 `--json` 渲染成表格或 JSON。[`usage_error`](command::usage_error) 让命令以 64 退出，
/// [`command_group!`] 给命令组写 `--help` 里的说明。prelude 只带 `Command`、`Output` 与 `usage_error`，表格与键值结果从这里引入。
pub mod command {
    pub use kxed_core::command::{
        assert_page_limits, empty_page, page_of, usage_error, Cell, Command, CommandArg,
        CommandProcess, IntoRow, Output, Record, Table, MAX_PAGE_LIMIT, MAX_RUN_ROWS, PAGE_LIMIT,
        USAGE_CODE,
    };
    #[cfg(unix)]
    pub use kxed_core::command::{prompt_password, prompt_secret};
}
pub use kxed_core::{command_group, username_or_id_command};

/// HTTP 路由、请求上下文、SSE 与 handler 常用 extractor。
pub mod http {
    pub use crate::protocol::http::sse;
    pub use crate::protocol::http::Etagged;
    pub use crate::protocol::{
        any, delete, get, head, on, options, patch, post, put, IntoMethodRoute, MethodRoute,
        ResourceRoutes, RouteGroup, Router,
    };
    /// [`Router`] 的作用域标记，只出现在类型里：应用写 `Router` 与 `RouteGroup` 两个名字即可。
    pub use crate::protocol::{Grouped, TopLevel};
    pub use axum::http::StatusCode;
    pub use axum::routing::MethodFilter;
    pub use kxed_core::{accepts_html, local_return_path, MAX_RETURN_PATH_BYTES};
    pub use kxed_core::{source_prefix, HttpDrainSignal, RequestContext};
    pub use kxed_core::{Collection, Cursor, PageLinks, PageMeta};

    /// handler 常用 extractor，解析失败返回带 `error` 码的 JSON；`multipart` feature 打开 multipart 解析，
    /// 总量受 `server.http.max_body_bytes` 约束。
    pub mod extract {
        #[cfg(feature = "multipart")]
        #[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
        pub use axum::extract::multipart::MultipartError;
        #[cfg(feature = "validate")]
        #[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
        pub use kxed_core::{validation_error, FieldViolation, Valid, ValidationRejection};
        pub use kxed_core::{
            Accepts, ClientIp, CursorQuery, Form, IdempotencyKeyHeader, Json, PageQuery, Path,
            Query,
        };
        #[cfg(feature = "multipart")]
        #[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
        pub use kxed_core::{FilePart, FileRule, FormPart, Multipart};
    }
}

/// WebSocket、业务 TCP 与 UDP 的连接、监听服务与连接身份 `Uid`。
pub mod net {
    pub use crate::protocol::{channels, channels_script};
    pub use crate::protocol::{Tcp, TcpService, Udp, UdpService, Ws, WsExt, WsFrame};
    pub use kxed_core::{ChannelCtx, ChannelParams, CloseReason, ConnectionId};
    pub use kxed_core::{ConnectionSink, WsRoutes};
    pub use kxed_fabric::Uid;

    /// `TcpService::with_codec` 接受的 tokio-util 编解码器；默认分帧等价于 little-endian、4 字节长度的 `LengthDelimitedCodec`。
    pub mod codec {
        pub use tokio_util::codec::{
            AnyDelimiterCodec, BytesCodec, Decoder, Encoder, LengthDelimitedCodec, LinesCodec,
        };
    }
}

/// 认证结果与 Guard：plugin 写入 `Identity`，handler 用 `Authenticated` 取出。
pub mod identity {
    pub use kxed_core::{
        Authenticated, Guard, GuardName, GuardNameError, Identity, IdentityError, IdentitySet,
        IdentitySetError, TaskIdentity,
    };
}

/// 失败分类与重试：[`CallFailure`](trait@crate::CallFailure) 的实现者按 [`FailureClass`](crate::error::FailureClass) 决定能否重试。
pub mod error {
    pub use kxed_core::{
        call_failure_error_of, AfterSideEffect, CallRetry, FailureClass, Retried, SideEffectFailure,
    };
    pub use kxed_fabric::Reject;
}

/// `#[dispatch]` 函数在选路、传输与超时上的失败。
pub mod dispatch {
    pub use crate::mailbox::DispatchError;
}

/// 面向 uid 与 topic 的推送、广播和在线查询。
pub mod presence {
    pub use crate::context::Broadcast;
    pub use crate::ctx::{AppCtxPresence, AppCtxPush};
    pub use crate::topic::{TopicMessage, TopicSubscription};
    pub use kxed_core::PushError;
    pub use kxed_presence::{
        BroadcastError, PresenceMember, TopicMembers, TopicMembersError, TopicPresence,
    };
}

/// Event 能力：发布只有 `ctx.emit(event).await` 一个入口，这里是它的 future 与错误。
pub mod event {
    pub use crate::assembly::{Emit, EmitError};
    pub use crate::ctx::AppCtxEvent;
    pub use kxed_event::Event;
}

/// Resident 能力：`ctx.resident::<R>(id)` 返回 `ResidentRef`，`call` 与 `notify` 失败返回 `ResidentCallError`，非法 id 也在这时报出。
pub mod resident {
    pub use kxed_resident::{
        AppCtxResidents, DeactivateReason, DeclaredResident, Handles, OwnershipToken,
        PlacementMetricsSnapshot, PlacementWatch, Resident, ResidentCallError, ResidentCallFuture,
        ResidentCtx, ResidentError, ResidentId, ResidentIdError, ResidentMetricsSnapshot,
        ResidentNotifyFuture, ResidentRef, ResidentService,
    };
}

/// Task 与 Cron 能力：`ctx.submit(task)` 返回 `Submit`，`.await` 失败为 `TaskSubmitError`；`TaskHandle::output` 失败为 `TaskOutputError`，`TaskService` 的查询与控制返回 `TaskLookupError`、`TaskControlError`。
pub mod task {
    pub use kxed_task::storage;
    pub use kxed_task::{AfterTrigger, AtTrigger, InstanceTrigger, TriggerError};
    pub use kxed_task::{
        AppCtxTasks, CancellationToken, ChildKey, ChildOutcomeOf, IntoCronScheduleId, IntoTaskId,
        MapChildOutcome, MapCtx, MapEmitError, MapReduceTask, MapReport, MapTask, NormalTask,
        ReduceCtx, TaskCtx, TaskFuture, TaskMiddleware, TaskMode, TaskNext, TaskOrigin, TaskSpec,
    };
    pub use kxed_task::{BatchProgress, TaskRate, Unique, UniquePolicy};
    pub use kxed_task::{
        CancelOutcome, DeadCensus, DeadLetter, DeadLetterCursor, DeadLetterFailure, DeadLetterPage,
        DeadLetterQuery, DeadLetterReplay, ParseDeadLetterCursorError, ParseTaskIdError,
        PendingCancelReport, ResultReadError, Submit, TaskBacklog, TaskControlError, TaskFailure,
        TaskHandle, TaskId, TaskInfo, TaskKeyError, TaskLookupError, TaskOutcome, TaskOutputError,
        TaskResult, TaskService, TaskStatus, TaskStatusError, TaskSubmitError,
    };
    pub use kxed_task::{
        CronCancelOutcome, CronControlError, CronHandle, CronLookupError, CronMisfire,
        CronOccurrence, CronOccurrenceCursor, CronOccurrenceId, CronOverlap, CronReadError,
        CronReconcileError, CronSchedule, CronScheduleError, CronScheduleId, CronScheduleInfo,
        CronSchedulePage, CronScheduleRow, CronTriggerError, IntoCronSchedule,
        ParseCronOccurrenceIdError, ParseCronScheduleIdError,
    };
    pub use kxed_task::{
        Exclusive, ExclusivePolicy, IdempotencyKey, QueueControlError, QueueState,
        RetentionWarnings, RetryPolicy, TaskAffinity, TaskOptionsError, TaskPriority,
    };
}

/// 启动 App 的进程入口：自建多线程 Tokio runtime 运行 `async fn main`，停机后 runtime 至多再等 2s，卡住的阻塞任务不会让进程挂住。
/// ```no_run
/// use kxed::prelude::*;
///
/// #[kxed::main]
/// async fn main() -> kxed::Result<()> {
///     App::new().run().await
/// }
/// ```
pub use kxed_macros::main;

/// 被标注的 `async fn` 首参是 `&AppCtx`，调用它就是一次 dispatch：调用方传自己的上下文选路，`N=1` 在本进程执行，`N>1` 由有执行资格的进程执行；函数体内首参是执行进程的上下文，不带调用方身份。
/// # Errors
/// 函数自己的 `Err(E)` 原样送回调用方；选路、传输与超时失败产生 [`dispatch::DispatchError`]，再经 `From<DispatchError>` 转成 `E`。
/// ```no_run
/// use kxed::prelude::*;
///
/// #[derive(Debug, Serialize, Deserialize, CallFailure)]
/// enum ReviewError {
///     #[call_failure(code = "text_blocked", status = 422, message = "text contains {0}")]
///     Blocked(String),
///     #[call_failure(transparent, from)]
///     Dispatch(DispatchError),
/// }
///
/// #[dispatch]
/// async fn review(_ctx: &AppCtx, text: String) -> Result<usize, ReviewError> {
///     match text.split_whitespace().find(|word| *word == "spam") {
///         Some(word) => Err(ReviewError::Blocked(word.to_owned())),
///         None => Ok(text.split_whitespace().count()),
///     }
/// }
///
/// async fn check(ctx: &AppCtx, text: String) -> Result<usize, AppErr> {
///     Ok(review(ctx, text).await?)
/// }
/// # fn main() {}
/// ```
pub use kxed_macros::dispatch;
/// 与 [`CallFailure`](trait@CallFailure) trait 同名的 derive：业务错误枚举按变体声明 code 与分类，见 `#[call_failure(..)]`。
pub use kxed_macros::CallFailure;
pub use kxed_macros::{event, handles, on, resident, task};

/// 宏展开的实现入口，不属于公开 API，任何版本都可能变化。与 capability crate 根路径同名的项让同一份宏展开既能落在 `kxed::__private`，也能落在直接依赖的 capability crate 上。
#[doc(hidden)]
pub mod __private {
    pub use crate::app::cli::{exit_code, record_argv};
    pub use crate::app::supervised::run_main;
    pub use crate::mailbox::{
        dispatch_error_from_reject, dispatch_local_until, dispatch_remote, dispatch_remote_until,
        dispatch_remote_until_detailed, dispatch_reply_bytes, dispatch_request,
        dispatch_request_bytes, dispatch_route, DispatchCall, DispatchError, DispatchFuture,
        DispatchProbe, DispatchRegistration, DispatchRemoteError, DispatchReply, DispatchRequest,
        DispatchRoute, EncodedLocal, ExactLocal, ReplyChecked, ReplyProbe, ReplyRejected,
        ReplyUnchecked, ReplyWire, SelectEncoded, SelectExact, WireExact, DISPATCH_KIND,
    };
    pub use crate::serialization::postcard_bytes_prefixed;
    pub use bytes::Bytes;
    pub use inventory;
    pub use kxed_core::command;
    pub use kxed_core::{config_section, ConfigCheckOutcome, ConfigError, ConfigSection};
    pub use kxed_core::{
        key_of, AppCtx, AppErr, CallFailure, FailureClass, SectionCheck, SideEffectFailure,
        WireShape, WireSurface,
    };
    pub use kxed_core::{
        AppCtx as __AppCtx, AppErr as __AppErr, WireShape as __WireShape,
        WireSurface as __WireSurface,
    };
    pub use kxed_event::__inventory;
    pub use kxed_event::{
        __event_codec, decode_payload, event_json_result, payload_bytes, postcard_from,
        DurableOnName, Event, EventCodecRegistration, EventJsonError, EventJsonResult, EventOn,
        EventOnOutcome, OnCall, OnDelivery, OnFuture,
    };
    pub use kxed_fabric::AskHandlerError;
    pub use kxed_resident::{
        __ResidentResult, accepts_message, decode_reply, decodes, dispatch_message, encode_message,
        erased_handle, erased_resident, resident_wire_shape, validate_residents, HandlesAttribute,
        MessageHandlerRegistration, Resident, ResidentCall, ResidentCallError, ResidentCtx,
        ResidentMessage, ResidentRegistration, ResidentReply, MAX_RESIDENT_MESSAGE_BYTES,
    };
    pub use kxed_task::{
        __TaskResult, ExclusivePolicy, MapReduceTask, MapReport, MapTask, RetryPolicy, TaskMode,
        TaskPriority, TaskRate, TaskRegistration, TaskSpec, UniquePolicy, DEFAULT_TASK_INPUT_BYTES,
        DEFAULT_TASK_RESULT_BYTES,
    };
    pub use serde as __serde;
    pub use serde_json as __serde_json;
}

#[cfg(doctest)]
#[doc = include_str!("../../../docs/PLUGIN.md")]
#[doc = include_str!("../../../docs/SPEC.md")]
#[cfg_attr(feature = "livecell-sdui", doc = include_str!("../../../docs/LIVECELL-COMPONENT.md"))]
mod contract_examples {}
