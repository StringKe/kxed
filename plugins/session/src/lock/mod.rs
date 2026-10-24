//! 会话锁：同一 session 的请求按 backend 租约串行。租约在 session 层保存 record 之后才释放，
//! 下一个请求读到的是上一个请求写完的 record。

mod held;

use crate::{SessionError, SessionKey, SessionRecords};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::AppErr;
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

/// `lease_duration` 与 `wait` 的上限。
const MAX_DURATION: Duration = Duration::from_secs(3600);
const FIRST_POLL: Duration = Duration::from_millis(10);
const MAX_POLL: Duration = Duration::from_millis(200);

thread_local! {
    /// 正在物化本 App 路由图、且 backend 不支持租约时为 backend 类型。
    static WITHOUT_LEASES: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// 本请求已持有租约的 session。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Holding(SessionKey);

/// session 层放进请求扩展的租约入口。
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

/// axum 对 handler 端点的 layer 是惰性的，先物化本 App 的路由图，图里的 `session_block` 在这里 panic，
/// host 把 transform 的 panic 收成启动错误；不读进程级状态，同进程的其他 App 不影响判定。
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

/// panic 穿出物化时也要清掉标记，否则同线程之后的路由构造会被误判。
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
    format!("session_block needs a session backend with leases, but {backend} does not implement SessionBackend::try_lease; use the memory, redis or database backend or implement the lease methods")
}

/// 路由 layer：同一 session 的请求按租约串行，`get(edit).layer(session_block(Duration::from_secs(10), Duration::from_secs(5)))`。
/// 等 `wait` 仍拿不到租约时返回 429 `session_busy` 加 `Retry-After`；持有者超过 `lease_duration` 未释放时租约自动失效。
/// 两个时长都不超过 1 小时，`lease_duration` 不为 0；本 App 路由图里有它而 backend 不支持租约时启动失败。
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

/// [`session_block`] 返回的 layer。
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
            let (session, leases) = match (session, leases) {
                (Some(session), Some(Leases::Backend(leases))) => (session, leases),
                (Some(_), Some(Leases::Missing(backend))) => {
                    return Ok(AppErr::wiring(without_leases(backend)).into_response());
                }
                _ => return Ok(not_installed().into_response()),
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
