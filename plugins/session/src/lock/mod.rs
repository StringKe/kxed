//! 会话锁：同一 session 的请求按 backend 租约串行。租约在 session 层保存 record 之后才释放，
//! 下一个请求读到的是上一个请求写完的 record。

mod held;

use crate::{SessionError, SessionKey, SessionRecords};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::time::Instant;
use tower::{Layer, Service};
use tower_sessions::session_store;

pub(crate) use held::HeldLease;

/// `lease_duration` 与 `wait` 的上限。
const MAX_DURATION: Duration = Duration::from_secs(3600);
const FIRST_POLL: Duration = Duration::from_millis(10);
const MAX_POLL: Duration = Duration::from_millis(200);

/// 进程内仍存活的 `session_block` layer 数；路由在 plugin start 之前建好，start 据此拒绝不支持租约的 backend。
static LIVE_LAYERS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn requested() -> bool {
    LIVE_LAYERS.load(Ordering::Acquire) > 0
}

#[derive(Debug)]
struct Registration;

impl Registration {
    fn new() -> Arc<Self> {
        LIVE_LAYERS.fetch_add(1, Ordering::AcqRel);
        Arc::new(Self)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        LIVE_LAYERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 本请求已持有租约的 session。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Holding(SessionKey);

/// session 层放进请求扩展的租约入口，只在 backend 支持租约时存在。
#[derive(Clone)]
pub(crate) struct Leases(pub(crate) SessionRecords);

/// 路由 layer：同一 session 的请求按租约串行，`get(edit).layer(session_block(Duration::from_secs(10), Duration::from_secs(5)))`。
/// 等 `wait` 仍拿不到租约时返回 429 `session_busy` 加 `Retry-After`；持有者超过 `lease_duration` 未释放时租约自动失效。
/// 两个时长都不超过 1 小时，`lease_duration` 不为 0；backend 不支持租约时 plugin start 失败。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[track_caller]
pub fn session_block(lease_duration: Duration, wait: Duration) -> SessionBlock {
    assert!(
        !lease_duration.is_zero() && lease_duration <= MAX_DURATION,
        "session_block lease_duration must be between 1ms and 1h"
    );
    assert!(
        wait <= MAX_DURATION,
        "session_block wait must not exceed 1h"
    );
    SessionBlock {
        lease_duration,
        wait,
        _registration: Registration::new(),
    }
}

/// [`session_block`] 返回的 layer。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct SessionBlock {
    lease_duration: Duration,
    wait: Duration,
    _registration: Arc<Registration>,
}

impl<S> Layer<S> for SessionBlock {
    type Service = SessionBlockService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        SessionBlockService {
            inner,
            block: self.clone(),
        }
    }
}

/// [`SessionBlock`] 包住的 service：拿到租约后调用内层，否则直接回错误响应。
#[derive(Clone, Debug)]
pub struct SessionBlockService<S> {
    inner: S,
    block: SessionBlock,
}

impl<S> Service<Request> for SessionBlockService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        let (lease_duration, wait) = (self.block.lease_duration, self.block.wait);
        let session = request
            .extensions()
            .get::<tower_sessions::Session>()
            .cloned();
        let leases = request.extensions().get::<Leases>().cloned();
        Box::pin(async move {
            let (Some(session), Some(Leases(leases))) = (session, leases) else {
                return Ok(not_installed().into_response());
            };
            // 没有 cookie 的请求会拿到新 id，不与任何请求共享 record。
            let Some(id) = session.id() else {
                return ready.call(request).await;
            };
            let key = SessionKey::of(&id);
            // 组与路由各挂一层时，外层已为本请求持有同一个租约，内层再取只会等自己到超时。
            if request.extensions().get::<Holding>() == Some(&Holding(key)) {
                return ready.call(request).await;
            }
            let held = match acquire(leases, key, lease_duration, wait).await {
                Ok(held) => held,
                Err(error) => return Ok(error.into_response()),
            };
            request.extensions_mut().insert(Holding(key));
            // 外层（如认证）在拿到租约之前读过的 record 可能已被上一个持有者改写，重新载入。
            if crate::store::loaded() && !session.is_modified() {
                if let Err(error) = session.load().await {
                    return Ok(AppErr::from(SessionError::from(error)).into_response());
                }
            }
            let Ok(mut response) = ready.call(request).await;
            response.extensions_mut().insert(held);
            Ok(response)
        })
    }
}

async fn acquire(
    leases: SessionRecords,
    key: SessionKey,
    lease_duration: Duration,
    wait: Duration,
) -> Result<HeldLease, AppErr> {
    let owner = owner().map_err(unavailable)?;
    let deadline = Instant::now() + wait;
    let mut pause = FIRST_POLL;
    loop {
        match leases.try_lease(key, owner, lease_duration).await {
            Ok(true) => return Ok(HeldLease::new(leases, key, owner)),
            Ok(false) => {}
            Err(error) => return Err(unavailable(error)),
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(AppErr::new(
                StatusCode::TOO_MANY_REQUESTS,
                "another request of this session is still running",
            )
            .with_code("session_busy")
            .with_retry_after(Duration::from_secs(1)));
        }
        tokio::time::sleep(pause.min(deadline - now)).await;
        pause = (pause * 2).min(MAX_POLL);
    }
}

fn owner() -> session_store::Result<u128> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        session_store::Error::Backend("system randomness is unavailable".to_owned())
    })?;
    Ok(u128::from_le_bytes(bytes))
}

fn unavailable(error: session_store::Error) -> AppErr {
    SessionError::from(tower_sessions::session::Error::Store(error)).into()
}

fn not_installed() -> AppErr {
    AppErr::wiring("session_block needs SessionPlugin; register it with App::new().plugin(SessionPlugin::new())")
        .with_code("state_not_registered")
}
