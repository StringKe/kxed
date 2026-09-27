use super::dispatch_load::DispatchReservation;
use super::dispatch_wire::invoke_dispatch;
use crate::{AppErr, AskErr, AskHandlerError, Bytes, Dest, Reject, Runtime};
use axum::http::StatusCode;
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
    pub(crate) target: kxed_fabric::NodeId,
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
    let local = runtime.fabric.local_id();
    let idle = runtime
        .fabric
        .local_task_eligible()
        .then(|| runtime.dispatch_load.reserve_idle_local())
        .flatten();
    let (target, reservation) = match idle {
        Some(reservation) => (local, reservation),
        None => runtime
            .dispatch_load
            .reserve(local, &runtime.fabric.eligible_task_load_snapshot())
            .map_err(dispatch_error_from_reject)?,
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
        AskErr::TooLarge => dispatch_error_from_reject(Reject::TooLarge),
        AskErr::Timeout => dispatch_timeout_error(),
        // 与超时同级：请求可能已被对端执行，HTTP 语义上同样是网关层无法确认结果。
        AskErr::Interrupted => AppErr::new(
            StatusCode::BAD_GATEWAY,
            "dispatch was interrupted before a reply arrived",
        ),
        AskErr::Handler(bytes) => AppErr::message(String::from_utf8_lossy(&bytes)),
    }
}

fn dispatch_timeout_error() -> AppErr {
    AppErr::new(StatusCode::GATEWAY_TIMEOUT, "dispatch timed out")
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

pub(super) async fn run_local_until<F: Future>(
    runtime: &Runtime,
    identity: &'static str,
    future: F,
    deadline: tokio::time::Instant,
) -> std::result::Result<F::Output, DispatchRemoteError> {
    let mut future = std::pin::pin!(future);
    let guarded = poll_fn(|context| {
        // timeout 会先 poll 业务；显式准入避免已过期但就绪的调用继续副作用。
        if tokio::time::Instant::now() >= deadline {
            return Poll::Ready(Err(DispatchRemoteError::Timeout));
        }
        // 远端执行进程把 panic 收成 500；本机调用同样收口，不能打穿调用方的连接任务。
        match std::panic::catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(context))) {
            Ok(poll) => poll.map(Ok),
            Err(_) => {
                runtime.handler_panicked("dispatch", identity);
                Poll::Ready(Err(DispatchRemoteError::HandlerPanic))
            }
        }
    });
    tokio::time::timeout_at(deadline, guarded)
        .await
        .unwrap_or(Err(DispatchRemoteError::Timeout))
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

#[doc(hidden)]
pub async fn dispatch_remote_until_detailed(
    route: DispatchRoute,
    kind: u16,
    payload: Bytes,
    deadline: tokio::time::Instant,
) -> std::result::Result<Bytes, DispatchRemoteError> {
    if route.is_local() {
        let identity =
            dispatch_registration(kind).map_or("unregistered", |registration| registration.name);
        return run_local_until(
            &route.runtime,
            identity,
            dispatch_local(kind, payload),
            deadline,
        )
        .await?
        .map_err(DispatchRemoteError::App);
    }
    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    if remaining.is_zero() {
        return Err(DispatchRemoteError::Timeout);
    }
    match route
        .runtime
        .fabric
        .ask(Dest::Node(route.target), kind, payload, remaining)
        .await
    {
        Ok(bytes) => Ok(bytes),
        Err(AskErr::Handler(bytes)) if bytes.as_ref() == kxed_fabric::HANDLER_PANIC_PAYLOAD => {
            Err(DispatchRemoteError::HandlerPanic)
        }
        Err(AskErr::Timeout) => Err(DispatchRemoteError::Timeout),
        Err(error) => Err(DispatchRemoteError::App(app_error_from_ask(error))),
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
        AskHandlerError::TooLarge => dispatch_error_from_reject(Reject::TooLarge),
    }
}
