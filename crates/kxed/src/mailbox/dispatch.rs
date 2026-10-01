use super::dispatch_load::DispatchReservation;
use super::dispatch_wire::{invoke_dispatch, SCHEMA_MISMATCH_PAYLOAD};
use crate::{AppErr, AskErr, AskHandlerError, Bytes, Dest, Reject, Runtime};
use axum::http::StatusCode;
use kxed_fabric::NodeId;
use std::collections::HashMap;
use std::future::{poll_fn, Future};
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::task::Poll;
use std::time::Duration;

inventory::collect!(DispatchReg);

const DEFAULT_DISPATCH_TIMEOUT: Duration = Duration::from_secs(5);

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
            Self::HandlerPanic => AppErr::message("dispatch handler panicked"),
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

#[doc(hidden)]
pub fn dispatch_error_from_reject(reject: Reject) -> AppErr {
    match reject {
        Reject::Busy => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "dispatch busy"),
        Reject::Closed => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "dispatch closed"),
        Reject::PeerDead => AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "dispatch peer is unavailable",
        ),
        Reject::NoRoute => AppErr::new(StatusCode::NOT_FOUND, "dispatch route was not found"),
        Reject::TooLarge => AppErr::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "dispatch payload is too large",
        ),
        Reject::Encode => AppErr::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch payload cannot be encoded",
        ),
    }
}

pub(crate) fn app_error_from_ask(error: AskErr) -> AppErr {
    match error {
        AskErr::Busy => dispatch_error_from_reject(Reject::Busy),
        AskErr::Overloaded => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "dispatch overloaded"),
        AskErr::Closed => dispatch_error_from_reject(Reject::Closed),
        AskErr::PeerDead => dispatch_error_from_reject(Reject::PeerDead),
        AskErr::NoRoute => dispatch_error_from_reject(Reject::NoRoute),
        // 请求帧在发出前已按帧上限判定，Ask 返回的 TooLarge 只可能来自 handler 执行后的应答。
        AskErr::TooLarge => dispatch_reply_undeliverable(),
        AskErr::Timeout => dispatch_timeout_error(),
        // 与超时同级：请求可能已被对端执行，HTTP 语义上同样是网关层无法确认结果。
        AskErr::Interrupted => AppErr::new(
            StatusCode::BAD_GATEWAY,
            "dispatch was interrupted before a reply arrived",
        ),
        // 对端在 handler 之前拒绝，调用未执行，可以安全重试。
        AskErr::Handler(bytes) if bytes.as_ref() == SCHEMA_MISMATCH_PAYLOAD => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "dispatch schema mismatch")
        }
        AskErr::Handler(bytes) => AppErr::message(String::from_utf8_lossy(&bytes)),
    }
}

fn dispatch_timeout_error() -> AppErr {
    AppErr::new(StatusCode::GATEWAY_TIMEOUT, "dispatch timed out")
}

/// handler 已执行、应答超出帧上限：与请求侧的 413 分开，调用方不会把它当成未执行而缩小参数重发。
fn dispatch_reply_undeliverable() -> AppErr {
    AppErr::new(StatusCode::BAD_GATEWAY, "dispatch reply undeliverable")
}

pub async fn dispatch_remote(
    route: DispatchRoute,
    kind: u16,
    payload: Bytes,
) -> std::result::Result<Bytes, AppErr> {
    dispatch_remote_until(route, kind, payload, dispatch_deadline()).await
}

#[doc(hidden)]
pub fn dispatch_deadline() -> tokio::time::Instant {
    tokio::time::Instant::now() + DEFAULT_DISPATCH_TIMEOUT
}

/// 业务 future 由调用方就地 pin，这里只持有引用，不在每层 async 状态机里各存一份。
pub(super) fn run_local_until<'a, F>(
    runtime: &'a Runtime,
    identity: &'static str,
    mut future: Pin<&'a mut F>,
    deadline: tokio::time::Instant,
) -> impl Future<Output = std::result::Result<F::Output, DispatchRemoteError>> + 'a
where
    F: Future + 'a,
{
    let mut expiry: Option<Pin<Box<tokio::time::Sleep>>> = None;
    poll_fn(move |context| {
        // 每次 poll 先看期限：已过期但就绪的调用不能继续副作用。
        if tokio::time::Instant::now() >= deadline {
            return Poll::Ready(Err(DispatchRemoteError::Timeout));
        }
        // 远端执行进程把 panic 收成 500；本机调用同样收口，不能打穿调用方的连接任务。
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| {
            kxed_core::within_handler(|| future.as_mut().poll(context))
        }));
        match polled {
            Ok(Poll::Ready(output)) => return Poll::Ready(Ok(output)),
            Ok(Poll::Pending) => {}
            Err(_) => {
                runtime.handler_panicked("dispatch", identity);
                return Poll::Ready(Err(DispatchRemoteError::HandlerPanic));
            }
        }
        // 首次挂起才登记计时器，首个 poll 就完成的调用不触碰 timer driver。
        let expiry = expiry.get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
        expiry
            .as_mut()
            .poll(context)
            .map(|()| Err(DispatchRemoteError::Timeout))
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
            let execution = std::pin::pin!(dispatch_local(kind, payload));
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
        return Err(AppErr::message("no dispatch handler"));
    };
    invoke_dispatch(registration, payload)
        .await
        .map_err(local_handler_error)
}

/// 与远端 `AskErr::Handler` 经 `app_error_from_ask` 得到的错误相同。
pub(super) fn local_handler_error(error: AskHandlerError) -> AppErr {
    match error {
        AskHandlerError::Handler(bytes) => AppErr::message(String::from_utf8_lossy(&bytes)),
        AskHandlerError::TooLarge => dispatch_reply_undeliverable(),
    }
}

#[cfg(test)]
mod reroute_tests {
    use super::*;

    #[test]
    fn only_never_delivered_outcomes_reroute_to_other_peers() {
        for error in [AskErr::Closed, AskErr::PeerDead, AskErr::NoRoute] {
            assert!(error.is_never_delivered(), "{error:?}");
        }
        for error in [
            AskErr::Busy,
            AskErr::Overloaded,
            AskErr::Timeout,
            AskErr::Interrupted,
            AskErr::TooLarge,
            AskErr::Handler(Bytes::new()),
        ] {
            assert!(!error.is_never_delivered(), "{error:?}");
        }
        for error in [AskErr::Busy, AskErr::Overloaded] {
            let app = app_error_from_ask(error);
            assert_eq!(app.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
    }
}
