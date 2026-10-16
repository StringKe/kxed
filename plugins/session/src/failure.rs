use axum::extract::Request;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::task::{Context, Poll};
use std::time::Instant;
use tower::Service;
use tower_sessions::session::Id;
use tower_sessions::session_store::Error;

tokio::task_local! {
    /// 本次 HTTP 请求里是否有 backend 调用失败。tower-sessions 保存失败时换成不带扩展的空 500，只能经任务本地变量传出。
    static FAILED: Cell<bool>;
    /// 本次请求里 load 失败过的 id。各 guard 依次读同一个 cookie session，失败不进缓存，重复调用只会再等一次期限。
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

const LOG_EVERY_SECS: u64 = 10;
static ANCHOR: OnceLock<Instant> = OnceLock::new();
static NEXT_LOG: AtomicU64 = AtomicU64::new(0);
static SUPPRESSED: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackendOp {
    Create,
    Save,
    Load,
    Delete,
}

impl BackendOp {
    pub(crate) const ALL: [Self; 4] = [Self::Create, Self::Save, Self::Load, Self::Delete];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Save => "save",
            Self::Load => "load",
            Self::Delete => "delete",
        }
    }
}

/// 存储故障期间每个请求都会失败，逐条日志没有增量信息：进程内每 10 秒至多一条，`suppressed` 是其间省略的次数。
/// 错误文本可能带 backend 地址，日志只写类别。
pub(crate) fn note(op: BackendOp, kind: &'static str) {
    let _ = FAILED.try_with(|failed| failed.set(true));
    // 单调时钟：墙钟回拨时按墙钟计的窗口会把故障日志压住回拨的时长。
    let now = ANCHOR.get_or_init(Instant::now).elapsed().as_secs();
    let due = || now >= NEXT_LOG.load(Ordering::Acquire);
    if due() {
        // 先取走计数再推进时刻：推进之后的失败只进入下一条日志的计数。
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            NEXT_LOG.store(now + LOG_EVERY_SECS, Ordering::Release);
            tracing::warn!(
                operation = op.as_str(),
                kind,
                suppressed,
                "session backend call failed"
            );
            return;
        }
    }
    SUPPRESSED.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn kind(error: &Error) -> &'static str {
    match error {
        Error::Encode(_) => "encode",
        Error::Decode(_) => "decode",
        Error::Backend(_) => "backend",
    }
}

/// 位于 session 层外侧：先还原内层为下发新 ID 暂报成 200 的 5xx，再在本次请求的 backend 调用失败且结果是 500 时改为 503，
/// 客户端据此区分存储暂时不可用与请求本身的错误。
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
    type Future = crate::rotation::ResponseFuture;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    // CookieManager 与 SessionManager 的 call 只同步解析 cookie 并装箱 future，backend 调用都在 poll 里，落在下面的 scope 内。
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
            crate::rotation::restore_status(&mut response);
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
