pub(crate) use super::dispatch_error::app_error_from_ask;
pub use super::dispatch_error::dispatch_error_from_reject;
pub(super) use super::dispatch_error::local_handler_error;
use super::dispatch_error::{dispatch_failure, dispatch_panic_error, dispatch_timeout_error};
use super::dispatch_guard::run_local_until;
use super::dispatch_load::DispatchReservation;
#[cfg(test)]
use super::dispatch_wire::DISPATCH_TIMEOUT_PAYLOAD;
use super::dispatch_wire::{invoke_dispatch, SCHEMA_MISMATCH_PAYLOAD};
use crate::{AppErr, AskErr, AskHandlerError, Bytes, Dest, Reject, Runtime};
use axum::http::StatusCode;
use kxed_fabric::NodeId;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

inventory::collect!(DispatchReg);

pub(super) const DEFAULT_DISPATCH_TIMEOUT: Duration = Duration::from_secs(5);

pub type DispatchFut =
    Pin<Box<dyn Future<Output = std::result::Result<Bytes, AskHandlerError>> + Send>>;
pub type DispatchCall = fn(Bytes) -> DispatchFut;

#[doc(hidden)]
pub struct DispatchReg {
    pub kind: u16,
    pub name: &'static str,
    pub version: u32,
    pub call: DispatchCall,
}

static DISPATCH_REGISTRY: LazyLock<HashMap<u16, &'static DispatchReg>> = LazyLock::new(|| {
    inventory::iter::<DispatchReg>
        .into_iter()
        .map(|registration| (registration.kind, registration))
        .collect()
});

pub(crate) fn initialize_dispatch_registry() {
    LazyLock::force(&DISPATCH_REGISTRY);
}

pub(crate) fn dispatch_registration(kind: u16) -> Option<&'static DispatchReg> {
    DISPATCH_REGISTRY.get(&kind).copied()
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
}

#[doc(hidden)]
pub enum DispatchRemoteError {
    App(AppErr),
    HandlerPanic,
    Timeout,
}

impl DispatchRemoteError {
    pub(super) fn into_app(self) -> AppErr {
        match self {
            Self::App(error) => error,
            Self::HandlerPanic => dispatch_panic_error(),
            Self::Timeout => dispatch_timeout_error(),
        }
    }
}

#[doc(hidden)]
pub fn dispatch_route() -> std::result::Result<DispatchRoute, AppErr> {
    let runtime = Runtime::current().map_err(dispatch_error_from_reject)?;
    reserve_route(runtime, &[]).map_err(dispatch_error_from_reject)
}

/// 候选集只含接纳新工作的节点；一个都没有而本机仍能执行时回落本机，
/// drain 中的进程因此还能跑完手上请求发起的调用，而不是得到 NoRoute。
fn reserve_route(
    runtime: Arc<Runtime>,
    excluded: &[NodeId],
) -> std::result::Result<DispatchRoute, Reject> {
    let fabric = &runtime.fabric;
    let local = fabric.local_id();
    let idle = (excluded.is_empty() && fabric.local_task_eligible())
        .then(|| runtime.dispatch_load.reserve_idle_local())
        .flatten();
    let (target, reservation) = match idle {
        Some(reservation) => (local, reservation),
        None => {
            let snapshot = fabric.eligible_task_load_snapshot();
            match runtime.dispatch_load.reserve(local, &snapshot, excluded) {
                Err(Reject::NoRoute) if fabric.local_task_capable() => {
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

pub async fn dispatch_remote(
    route: DispatchRoute,
    kind: u16,
    payload: Bytes,
) -> std::result::Result<Bytes, AppErr> {
    dispatch_remote_until(route, kind, payload, dispatch_deadline()).await
}

/// 读 `dispatch.timeout`；进程尚未启动或已停机时退回默认值，调用随后会以 503 结束。
#[doc(hidden)]
pub fn dispatch_deadline() -> tokio::time::Instant {
    tokio::time::Instant::now() + dispatch_timeout()
}

/// 调用方期限与执行侧上限共用 `dispatch.timeout`，集群内各进程必须配置成同一个值。
fn dispatch_timeout() -> Duration {
    crate::active_runtime_weak()
        .upgrade()
        .map_or(DEFAULT_DISPATCH_TIMEOUT, |runtime| {
            runtime.limits.dispatch_timeout
        })
}

/// 按已编码帧执行的入口：选中本机时同样解开信封并恢复操作者。
/// `#[dispatch]` 的本机选路走 `dispatch_local_until`，不构造这份信封。
#[doc(hidden)]
pub async fn dispatch_remote_until(
    route: DispatchRoute,
    kind: u16,
    payload: Bytes,
    deadline: tokio::time::Instant,
) -> std::result::Result<Bytes, AppErr> {
    dispatch_remote_until_detailed(route, kind, payload, deadline)
        .await
        .map_err(DispatchRemoteError::into_app)
}

/// Closed、PeerDead、NoRoute 证明从未送达，改投其他候选或本机，含首次投递最多这么多轮。Busy 与 Overloaded 只回落本机、不再压给别的远端节点；
/// 版本不符（滚动升级期的旧进程）优先回落版本必然一致的本机。本机也不能执行时以 503 返回。可能已执行的结局一律不重发。
const MAX_DISPATCH_ROUTES: usize = 3;

fn is_schema_mismatch(error: &AskErr) -> bool {
    matches!(error, AskErr::Handler(bytes) if bytes.as_ref() == SCHEMA_MISMATCH_PAYLOAD)
}

fn local_route(runtime: Arc<Runtime>) -> std::result::Result<DispatchRoute, Reject> {
    if !runtime.fabric.local_task_capable() {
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
    kind: u16,
    payload: Bytes,
    deadline: tokio::time::Instant,
) -> std::result::Result<Bytes, DispatchRemoteError> {
    if payload.len() > kxed_fabric::MAX_PAYLOAD {
        return Err(DispatchRemoteError::App(dispatch_error_from_reject(
            Reject::TooLarge,
        )));
    }
    let mut rejected = Vec::new();
    loop {
        if route.is_local() {
            let identity = dispatch_registration(kind)
                .map_or("unregistered", |registration| registration.name);
            let execution = std::pin::pin!(Some(dispatch_local(kind, payload)));
            return run_local_until(&route.runtime, identity, execution, deadline)
                .await?
                .map_err(DispatchRemoteError::App);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(DispatchRemoteError::Timeout);
        }
        let error = match route
            .runtime
            .fabric
            .ask(Dest::Node(route.target), kind, payload.clone(), remaining)
            .await
        {
            Ok(bytes) => return Ok(bytes),
            Err(AskErr::Handler(bytes)) if bytes.as_ref() == kxed_fabric::HANDLER_PANIC_PAYLOAD => {
                return Err(DispatchRemoteError::HandlerPanic)
            }
            Err(AskErr::Timeout) => return Err(DispatchRemoteError::Timeout),
            Err(error) => error,
        };
        let backpressure = error.is_backpressure();
        let mismatch = is_schema_mismatch(&error);
        if !(error.is_never_delivered() || backpressure || mismatch)
            || rejected.len() + 1 >= MAX_DISPATCH_ROUTES
        {
            return Err(DispatchRemoteError::App(app_error_from_ask(error)));
        }
        rejected.push(route.target);
        let runtime = route.runtime.clone();
        drop(route);
        let next = if backpressure || (mismatch && runtime.fabric.local_task_capable()) {
            local_route(runtime)
        } else {
            reserve_route(runtime, &rejected)
        };
        route = next.map_err(|_| DispatchRemoteError::App(app_error_from_ask(error)))?;
    }
}

async fn dispatch_local(kind: u16, payload: Bytes) -> std::result::Result<Bytes, AppErr> {
    let Some(registration) = dispatch_registration(kind) else {
        return Err(dispatch_failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "no dispatch handler",
            "dispatch_not_registered",
        ));
    };
    invoke_dispatch(registration, payload)
        .await
        .map_err(local_handler_error)
}

#[cfg(test)]
mod reroute_tests;
