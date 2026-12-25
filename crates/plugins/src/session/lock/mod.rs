//! 同会话并发请求串行锁：基于后端租约排队，并在当前请求的会话记录落库完成后才释放租约，保证下一请求读到最新状态。

mod held;

use crate::session::{SessionError, SessionKey, SessionRecords};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use kxed_core::plugin::PublicHttpGraphs;
use std::cell::Cell;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::time::Instant;
use tower::{Layer, Service};
use tower_sessions::session_store;

pub(crate) use held::HeldLease;

const MAX_DURATION: Duration = Duration::from_secs(3600);
const FIRST_POLL: Duration = Duration::from_millis(10);
const MAX_POLL: Duration = Duration::from_millis(200);

thread_local! {
    static WITHOUT_LEASES: Cell<Option<&'static str>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Holding(SessionKey);

#[derive(Clone)]
pub(crate) enum Leases {
    Backend(SessionRecords),
    Missing(&'static str),
}

impl Leases {
    pub(crate) fn of(store: &SessionRecords) -> Self {
        if store.supports_lease() {
            Self::Backend(store.clone())
        } else {
            Self::Missing(store.backend_kind())
        }
    }
}

/// 在当前应用的路由物化阶段检查后端是否支持租约，不支持且路由挂载了 [`session_block`] 时令启动报错。
pub(crate) fn reject_without_leases(graphs: PublicHttpGraphs, leases: &Leases) -> PublicHttpGraphs {
    let Leases::Missing(backend) = *leases else {
        return graphs;
    };
    let _scope = Materializing::enter(backend);
    let (http, websocket) = graphs.into_parts();
    PublicHttpGraphs::new(
        http.with_state(()),
        websocket.map(|router| router.with_state(())),
    )
}

struct Materializing(Option<&'static str>);

impl Materializing {
    fn enter(backend: &'static str) -> Self {
        Self(WITHOUT_LEASES.replace(Some(backend)))
    }
}

impl Drop for Materializing {
    fn drop(&mut self) {
        WITHOUT_LEASES.set(self.0);
    }
}

fn without_leases(backend: &str) -> String {
    format!(
        "session_block needs a session backend with leases, but {backend} does not implement SessionBackend::try_lease; use the memory, redis or database backend or implement the lease methods"
    )
}

/// 构造串行化同一会话并发请求的路由中间件层。
/// 等待超过 `wait` 仍未取得租约时返回 429 `session_busy` 与 `Retry-After: 1`；持有者超过 `lease_duration` 未释放时租约自动到期。
/// `lease_duration` 须在 `1ms..=1h` 内，`wait` 不超过 `1h`；当前后端不支持租约时应用启动失败。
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
    }
}

/// [`session_block`] 返回的路由 `Layer`。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct SessionBlock {
    lease_duration: Duration,
    wait: Duration,
}

impl<S> Layer<S> for SessionBlock {
    type Service = SessionBlockService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        if let Some(backend) = WITHOUT_LEASES.get() {
            panic!("{}", without_leases(backend));
        }
        SessionBlockService {
            inner,
            block: self.clone(),
        }
    }
}

/// [`SessionBlock`] 包装生成的 Tower `Service`。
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
            let (session, leases) = match (session, leases) {
                (Some(session), Some(Leases::Backend(leases))) => (session, leases),
                (Some(_), Some(Leases::Missing(backend))) => {
                    return Ok(AppErr::wiring(without_leases(backend)).into_response());
                }
                _ => return Ok(not_installed().into_response()),
            };
            let Some(id) = session.id() else {
                return ready.call(request).await;
            };
            let key = SessionKey::of(&id);
            // 嵌套挂载多层 session_block 时直接复用外层已获取的同一会话租约，防止自锁。
            if request.extensions().get::<Holding>() == Some(&Holding(key)) {
                return ready.call(request).await;
            }
            let held = match acquire(leases, key, lease_duration, wait).await {
                Ok(held) => held,
                Err(error) => return Ok(error.into_response()),
            };
            request.extensions_mut().insert(Holding(key));
            // 若外层中间件在获锁前预读过会话，获锁后重新载入以观察上一持有者提交的改动。
            if crate::session::store::loaded()
                && !session.is_modified()
                && let Err(error) = session.load().await
            {
                return Ok(AppErr::from(SessionError::from(error)).into_response());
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
