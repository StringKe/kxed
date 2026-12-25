mod error;
mod exact;
mod guard;
mod load;
mod local;
mod wire;

use crate::AppCtx;
#[cfg(test)]
use crate::AppErr;
use crate::server::Runtime;
use bytes::Bytes;
pub(crate) use error::dispatch_error_from_ask;
use error::local_handler_error;
pub use error::{DispatchError, dispatch_error_from_reject};
pub use exact::{
    DispatchProbe, EncodedLocal, ExactLocal, ReplyChecked, ReplyProbe, ReplyRejected,
    ReplyUnchecked, ReplyWire, SelectEncoded, SelectExact, WireExact,
};
pub(super) use guard::ContainedDispatch;
use guard::run_local_until;
#[cfg(test)]
use kxed_core::http::StatusCode;
use kxed_runtime::fabric::{AskError, AskHandlerError, Dest, NodeId, Reject};
pub(crate) use load::DispatchLoad;
use load::DispatchReservation;
pub use local::{decode_dispatch_args, dispatch_local_until};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
#[cfg(feature = "fuzz")]
pub(crate) use wire::dispatch_envelope;
pub(crate) use wire::render_dispatch_metrics;
pub(super) use wire::{
    DISPATCH_TIMEOUT_PAYLOAD, SCHEMA_MISMATCH_PAYLOAD, invoke_dispatch, split_key,
};
pub use wire::{
    DispatchReply, DispatchRequest, dispatch_reply_bytes, dispatch_request, dispatch_request_bytes,
};

inventory::collect!(DispatchRegistration);

pub type DispatchFuture =
    Pin<Box<dyn Future<Output = std::result::Result<Bytes, AskHandlerError>> + Send>>;
/// 执行侧入口：`AppCtx` 是执行进程的上下文，不带调用方的 request scope。
pub type DispatchCall = fn(AppCtx, Bytes) -> DispatchFuture;

/// 全部 `#[dispatch]` 共用的 Fabric kind；函数由帧头的 64 位键区分。
pub const DISPATCH_KIND: u16 = kxed_runtime::fabric::KIND_RESERVED + 1;

#[doc(hidden)]
pub struct DispatchRegistration {
    pub key: u64,
    pub name: &'static str,
    /// 名字由 `name = ".."` 显式写出；为 false 时取函数名。
    pub explicit: bool,
    /// 声明所在的 `module_path!()::function`，只用于冲突诊断。
    pub source: &'static str,
    pub version: u32,
    pub call: DispatchCall,
}

static DISPATCH_REGISTRY: LazyLock<HashMap<u64, &'static DispatchRegistration>> =
    LazyLock::new(|| {
        inventory::iter::<DispatchRegistration>
            .into_iter()
            .map(|registration| (registration.key, registration))
            .collect()
    });

pub(crate) fn initialize_dispatch_registry() {
    LazyLock::force(&DISPATCH_REGISTRY);
}

pub(crate) fn dispatch_registration(key: u64) -> Option<&'static DispatchRegistration> {
    DISPATCH_REGISTRY.get(&key).copied()
}

#[doc(hidden)]
pub struct DispatchRoute {
    pub(crate) runtime: Arc<Runtime>,
    pub(crate) target: NodeId,
    _reservation: DispatchReservation,
}

impl DispatchRoute {
    pub fn is_local(&self) -> bool {
        self.target == self.runtime.fabric.local_id()
    }

    /// 调用方期限与执行侧上限共用 `dispatch.timeout`，集群内各进程必须配置成同一个值。
    pub fn deadline(&self) -> tokio::time::Instant {
        tokio::time::Instant::now() + self.runtime.limits.dispatch_timeout
    }
}

#[doc(hidden)]
pub enum DispatchRemoteError {
    Dispatch(DispatchError),
    HandlerPanic,
    Timeout,
}

impl DispatchRemoteError {
    pub(super) fn into_dispatch(self) -> DispatchError {
        match self {
            Self::Dispatch(error) => error,
            Self::HandlerPanic => DispatchError::Panic,
            Self::Timeout => DispatchError::Timeout,
        }
    }
}

/// runtime 取自调用方 `AppCtx` 的 `AppState`；停机后 `AppState` 仍可达，所以按运行状态判定。
/// 命令进程不执行 Task 也不在集群里，没有执行进程可选：直接 `NoExecutor`，不在自己的空状态上执行函数体。
/// 是不是命令进程读视图里启动时记下的结论，每次调用只取一次 state。
#[doc(hidden)]
pub fn dispatch_route(ctx: &AppCtx) -> std::result::Result<DispatchRoute, DispatchError> {
    let Some(view) = ctx.state::<crate::assembly::RuntimeViewState>() else {
        return Err(if crate::context::offline_command_process(ctx) {
            DispatchError::NoExecutor
        } else {
            dispatch_error_from_reject(Reject::Closed)
        });
    };
    if view.command_process {
        return Err(DispatchError::NoExecutor);
    }
    let runtime = crate::context::operational(&view).map_err(dispatch_error_from_reject)?;
    if !membership_formed(&runtime) {
        return Err(DispatchError::Unavailable);
    }
    reserve_route(runtime, &[]).map_err(dispatch_error_from_reject)
}

/// 集群未达声明规模时选路只看到部分成员，调用会集中压到先起的进程上；以可重试的 503 拒绝。
fn membership_formed(runtime: &Runtime) -> bool {
    let expected = runtime.limits.dispatch_expected_nodes;
    expected <= 1 || runtime.fabric.live_nodes().len() >= expected
}

/// 候选集只含接纳新工作的节点；一个都没有而本机仍能执行时回落本机，drain 中的进程因此还能跑完手上请求发起的调用，而不是得到 `DispatchError::NoExecutor`。
fn reserve_route(
    runtime: Arc<Runtime>,
    excluded: &[NodeId],
) -> std::result::Result<DispatchRoute, Reject> {
    let fabric = &runtime.fabric;
    let local = fabric.local_id();
    let idle = (excluded.is_empty() && fabric.is_local_task_eligible())
        .then(|| runtime.dispatch_load.reserve_idle_local())
        .flatten();
    let (target, reservation) = match idle {
        Some(reservation) => (local, reservation),
        None => {
            let snapshot = fabric.eligible_task_load_snapshot();
            match runtime.dispatch_load.reserve(local, &snapshot, excluded) {
                Err(Reject::NoRoute) if fabric.is_local_task_capable() => {
                    (local, runtime.dispatch_load.reserve_local())
                }
                reserved => reserved?,
            }
        }
    };
    Ok(DispatchRoute {
        runtime,
        target,
        _reservation: reservation,
    })
}

/// `payload` 是 `dispatch_request` 编出的完整帧（键头加信封）。
pub async fn dispatch_remote(
    route: DispatchRoute,
    payload: Bytes,
) -> std::result::Result<Bytes, DispatchError> {
    let deadline = route.deadline();
    dispatch_remote_until(route, payload, deadline).await
}

/// 按已编码帧执行的入口：选中本机时同样解开信封并恢复操作者。
/// `#[dispatch]` 的本机选路走 `dispatch_local_until`，不构造这份信封。
#[doc(hidden)]
pub async fn dispatch_remote_until(
    route: DispatchRoute,
    payload: Bytes,
    deadline: tokio::time::Instant,
) -> std::result::Result<Bytes, DispatchError> {
    dispatch_remote_until_detailed(route, payload, deadline)
        .await
        .map_err(DispatchRemoteError::into_dispatch)
}

/// Closed、PeerDead、NoRoute 证明从未送达，改投其他候选或本机，含首次投递最多这么多轮。Busy 与 Overloaded 只回落本机，不转发给其他远端节点；
/// 版本不符时优先回落版本必然一致的本机。本机也不能执行时以 503 返回。可能已执行的结局一律不重发。
const MAX_DISPATCH_ROUTES: usize = 3;

fn is_schema_mismatch(error: &AskError) -> bool {
    matches!(error, AskError::Handler(bytes) if bytes.as_ref() == SCHEMA_MISMATCH_PAYLOAD)
}

fn local_route(runtime: Arc<Runtime>) -> std::result::Result<DispatchRoute, Reject> {
    if !runtime.fabric.is_local_task_capable() {
        return Err(Reject::Busy);
    }
    let target = runtime.fabric.local_id();
    let reservation = runtime.dispatch_load.reserve_local();
    Ok(DispatchRoute {
        runtime,
        target,
        _reservation: reservation,
    })
}

#[doc(hidden)]
pub async fn dispatch_remote_until_detailed(
    mut route: DispatchRoute,
    payload: Bytes,
    deadline: tokio::time::Instant,
) -> std::result::Result<Bytes, DispatchRemoteError> {
    if payload.len() > kxed_runtime::fabric::MAX_PAYLOAD {
        return Err(DispatchRemoteError::Dispatch(DispatchError::TooLarge));
    }
    let mut rejected = Vec::new();
    loop {
        if route.is_local() {
            let registration = split_key(&payload).and_then(|(key, _)| dispatch_registration(key));
            let identity = registration.map_or("unregistered", |registration| registration.name);
            let app = AppCtx::new(route.runtime.plugin_state.clone());
            let execution = std::pin::pin!(Some(dispatch_local(app, payload)));
            return run_local_until(&route.runtime, identity, execution, deadline)
                .await?
                .map_err(DispatchRemoteError::Dispatch);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(DispatchRemoteError::Timeout);
        }
        let error = match route
            .runtime
            .fabric
            .ask(
                Dest::Node(route.target),
                DISPATCH_KIND,
                payload.clone(),
                remaining,
            )
            .await
        {
            Ok(bytes) => return Ok(bytes),
            Err(AskError::Handler(bytes))
                if bytes.as_ref() == kxed_runtime::fabric::HANDLER_PANIC_PAYLOAD =>
            {
                return Err(DispatchRemoteError::HandlerPanic);
            }
            Err(AskError::Timeout) => return Err(DispatchRemoteError::Timeout),
            Err(error) => error,
        };
        let backpressure = error.is_backpressure();
        let mismatch = is_schema_mismatch(&error);
        if !(error.is_never_delivered() || backpressure || mismatch)
            || rejected.len() + 1 >= MAX_DISPATCH_ROUTES
        {
            return Err(DispatchRemoteError::Dispatch(dispatch_error_from_ask(
                error,
            )));
        }
        rejected.push(route.target);
        let runtime = route.runtime.clone();
        drop(route);
        let next = if backpressure || (mismatch && runtime.fabric.is_local_task_capable()) {
            local_route(runtime)
        } else {
            reserve_route(runtime, &rejected)
        };
        route = next.map_err(|_| DispatchRemoteError::Dispatch(dispatch_error_from_ask(error)))?;
    }
}

async fn dispatch_local(app: AppCtx, frame: Bytes) -> std::result::Result<Bytes, DispatchError> {
    let Some((key, envelope)) = split_key(&frame) else {
        return Err(DispatchError::Decode);
    };
    let Some(registration) = dispatch_registration(key) else {
        return Err(DispatchError::NotRegistered);
    };
    invoke_dispatch(registration, app, envelope)
        .await
        .map_err(local_handler_error)
}

#[cfg(test)]
mod tests;
