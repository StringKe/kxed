#[cfg(not(all(kxed_loom, test)))]
use super::announce::Announce;
use crate::session::metrics::SessionBackendOperation;
use axum::extract::Request;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
#[cfg(not(all(kxed_loom, test)))]
use std::sync::OnceLock;
use std::task::{Context, Poll};
#[cfg(not(all(kxed_loom, test)))]
use std::time::Instant;
use tower::Service;
use tower_sessions::session::Id;
use tower_sessions::session_store::Error;

tokio::task_local! {
    /// 当前请求内是否发生过存储后端故障，用于将响应写回阶段的 500 统一转换为 503。
    static FAILED: Cell<bool>;
    /// 当前请求内读取失败过的会话 ID，避免多个提取器对同一故障会话重复等待超时。
    static FAILED_LOADS: RefCell<Vec<Id>>;
}

pub(crate) fn load_failed_before(id: &Id) -> bool {
    FAILED_LOADS
        .try_with(|failed| failed.borrow().contains(id))
        .unwrap_or(false)
}

pub(crate) fn note_load_failure(id: &Id) {
    let _ = FAILED_LOADS.try_with(|failed| failed.borrow_mut().push(*id));
}

#[cfg(not(all(kxed_loom, test)))]
const LOG_EVERY_SECS: u64 = 10;
#[cfg(not(all(kxed_loom, test)))]
static ANCHOR: OnceLock<Instant> = OnceLock::new();
#[cfg(not(all(kxed_loom, test)))]
static ANNOUNCE: Announce = Announce::new();

/// 记录后端故障并按单调时钟每 10 秒限频告警，日志仅输出操作与错误类别以防泄露连接串。
pub(crate) fn note(operation: SessionBackendOperation, kind: &'static str) {
    let _ = FAILED.try_with(|failed| failed.set(true));
    #[cfg(not(all(kxed_loom, test)))]
    {
        let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
        if let Some(suppressed) = ANNOUNCE.enter(now, LOG_EVERY_SECS) {
            tracing::warn!(
                operation = operation.as_str(),
                kind,
                suppressed,
                "session backend call failed"
            );
        }
    }
    #[cfg(all(kxed_loom, test))]
    let _ = (operation, kind);
}

pub(crate) fn kind(error: &Error) -> &'static str {
    match error {
        Error::Encode(_) => "encode",
        Error::Decode(_) => "decode",
        Error::Backend(_) => "backend",
    }
}

/// 会话层外侧守卫：在会话写回存储后释放 [`crate::session::session_block`] 租约、还原被暂存的 5xx 状态码，并将后端故障导致的 500 映射为带 `Retry-After: 1` 的 503。
#[derive(Clone)]
pub(crate) struct BackendGuard<S> {
    inner: S,
}

impl<S> BackendGuard<S> {
    pub(crate) fn new(inner: S) -> Self {
        Self { inner }
    }
}

impl<S> Service<Request> for BackendGuard<S>
where
    S: Service<Request, Response = Response, Error = Infallible>,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = super::rotation::ResponseFuture;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let handled = FAILED_LOADS.scope(RefCell::new(Vec::new()), self.inner.call(request));
        Box::pin(async move {
            let (failed, response) = FAILED
                .scope(Cell::new(false), async move {
                    let response = handled.await;
                    (FAILED.with(Cell::get), response)
                })
                .await;
            let Ok(mut response) = response;
            if let Some(held) = response
                .extensions_mut()
                .remove::<crate::session::lock::HeldLease>()
            {
                held.release().await;
            }
            super::rotation::restore_status(&mut response);
            if failed && response.status() == StatusCode::INTERNAL_SERVER_ERROR {
                *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, HeaderValue::from_static("1"));
            }
            Ok(response)
        })
    }
}
