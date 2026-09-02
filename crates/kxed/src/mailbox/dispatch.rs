use crate::{AppErr, AskErr, AskHandlerError, Bytes, Dest, NodeCapabilities, Reject, Runtime};
use axum::http::StatusCode;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

inventory::collect!(DispatchReg);

const DEFAULT_DISPATCH_TIMEOUT: Duration = Duration::from_secs(5);

#[doc(hidden)]
#[derive(serde::Serialize, serde::Deserialize)]
pub enum DispatchReply<T, E> {
    Ok(T),
    BusinessErr(E),
}

pub type DispatchFut =
    Pin<Box<dyn Future<Output = std::result::Result<Bytes, AskHandlerError>> + Send>>;
pub type DispatchCall = fn(Bytes) -> DispatchFut;

#[doc(hidden)]
pub struct DispatchReg {
    pub kind: u16,
    pub name: &'static str,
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

pub(super) fn dispatch_registration(kind: u16) -> Option<&'static DispatchReg> {
    DISPATCH_REGISTRY.get(&kind).copied()
}

#[doc(hidden)]
pub struct DispatchRoute {
    pub(crate) runtime: Arc<Runtime>,
    pub(crate) target: kxed_fabric::NodeId,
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
    fn into_app(self) -> AppErr {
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
    let target = runtime.fabric.least_busy();
    if target == runtime.fabric.local_id()
        && !runtime
            .capabilities
            .contains(NodeCapabilities::TASK_EXECUTION)
    {
        return Err(dispatch_error_from_reject(Reject::NoRoute));
    }
    Ok(DispatchRoute { runtime, target })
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

#[doc(hidden)]
pub async fn dispatch_local_until<F, T, E>(
    future: F,
    deadline: tokio::time::Instant,
) -> std::result::Result<T, E>
where
    F: Future<Output = std::result::Result<T, E>>,
    E: From<AppErr>,
{
    match tokio::time::timeout_at(deadline, future).await {
        Ok(result) => result,
        Err(_) => Err(E::from(dispatch_timeout_error())),
    }
}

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
        return match tokio::time::timeout_at(deadline, dispatch_local(kind, payload)).await {
            Ok(result) => result.map_err(DispatchRemoteError::App),
            Err(_) => Err(DispatchRemoteError::Timeout),
        };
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
    (registration.call)(payload)
        .await
        .map_err(|error| match error {
            AskHandlerError::Handler(bytes) => AppErr::message(String::from_utf8_lossy(&bytes)),
            AskHandlerError::TooLarge => dispatch_error_from_reject(Reject::TooLarge),
        })
}
