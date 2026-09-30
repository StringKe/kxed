use axum::extract::Request;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tower_sessions::session_store::Error;

tokio::task_local! {
    /// 本次 HTTP 请求里是否有 backend 调用失败。tower-sessions 保存失败时换成不带扩展的空 500，只能经任务本地变量传出。
    static FAILED: Cell<bool>;
}

const LOG_EVERY_SECS: u64 = 10;
static LAST_LOG: AtomicU64 = AtomicU64::new(0);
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
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let due = || {
        now >= LAST_LOG
            .load(Ordering::Acquire)
            .saturating_add(LOG_EVERY_SECS)
    };
    if due() {
        // 先取走计数再推进时刻：推进之后的失败只进入下一条日志的计数。
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if due() {
            let suppressed = SUPPRESSED.swap(0, Ordering::AcqRel);
            LAST_LOG.store(now, Ordering::Release);
            tracing::warn!(
                op = op.as_str(),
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

/// 位于 session 层外侧：本次请求的 backend 调用失败且结果是 500 时改为 503，
/// 客户端据此区分存储暂时不可用与请求本身的错误。
pub(crate) async fn unavailable_as_503(request: Request, next: Next) -> Response {
    let (failed, mut response) = FAILED
        .scope(Cell::new(false), async move {
            let response = next.run(request).await;
            (FAILED.with(Cell::get), response)
        })
        .await;
    if failed && response.status() == StatusCode::INTERNAL_SERVER_ERROR {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        response
            .headers_mut()
            .insert(RETRY_AFTER, HeaderValue::from_static("1"));
    }
    response
}
