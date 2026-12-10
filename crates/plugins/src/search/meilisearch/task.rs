use crate::search::http::HttpClient;
use crate::search::SearchError;
use kxed_utils::log_gate::LogWindow;
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Deserialize)]
pub(super) struct TaskHandle {
    #[serde(rename = "taskUid")]
    pub(super) task_uid: u64,
}

#[derive(Deserialize)]
pub(crate) struct TaskStatus {
    status: String,
    #[serde(default)]
    error: Option<TaskFailure>,
}

#[derive(Clone, Deserialize)]
pub(crate) struct TaskFailure {
    pub(super) code: String,
    #[serde(default, rename = "type")]
    pub(super) kind: String,
}

impl TaskFailure {
    /// `internal` 与 `system` 是机器、磁盘或容量问题，与文档内容无关，整批稍后重试。
    pub(crate) fn transient(&self) -> bool {
        matches!(self.kind.as_str(), "internal" | "system")
    }

    /// 引擎的 `message` 可能带文档字段值，返回值与 dead letter 原因只保留错误码。
    pub(crate) fn reason(&self, operation: &str) -> String {
        let code = if !self.code.is_empty()
            && self.code.len() <= 64
            && self
                .code
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        {
            self.code.as_str()
        } else {
            "unknown"
        };
        format!("meilisearch {operation} task failed with code {code}")
    }

    pub(crate) fn error(&self, operation: &str) -> SearchError {
        if self.transient() {
            SearchError::Unavailable
        } else {
            SearchError::Engine(self.reason(operation))
        }
    }
}

#[derive(Deserialize)]
struct SwapTasks {
    results: Vec<SwapTask>,
}

#[derive(Deserialize)]
struct SwapTask {
    uid: u64,
    #[serde(default)]
    details: Option<SwapDetails>,
}

#[derive(Deserialize)]
struct SwapDetails {
    #[serde(default)]
    swaps: Vec<SwapPair>,
}

#[derive(Deserialize)]
struct SwapPair {
    indexes: [String; 2],
}

/// 查找最近一次未失败的 `alias` 与 `physical` 互换 task；物理索引名带时间戳且仅互换一次，命中即表明互换已提交，避免重复互换导致数据反转。
pub(super) async fn find_swap(
    http: &HttpClient,
    alias: &str,
    physical: &str,
) -> Result<Option<u64>, SearchError> {
    let path = "tasks?types=indexSwap&statuses=enqueued,processing,succeeded&limit=1000";
    let reply = http
        .json::<(), SwapTasks>(Method::GET, path, None, "swap_alias")
        .await?;
    let tasks = reply.ok(http, "swap_alias")?;
    Ok(tasks
        .results
        .into_iter()
        .find(|task| {
            task.details.as_ref().is_some_and(|details| {
                details.swaps.iter().any(|pair| {
                    pair.indexes.iter().any(|name| name == alias)
                        && pair.indexes.iter().any(|name| name == physical)
                })
            })
        })
        .map(|task| task.uid))
}

pub(crate) enum Outcome {
    Succeeded,
    Failed(TaskFailure),
}

pub(super) async fn wait(
    http: &HttpClient,
    task_uid: u64,
    timeout: Duration,
    operation: &'static str,
) -> Result<Outcome, SearchError> {
    wait_until(http, task_uid, Instant::now() + timeout, operation).await
}

/// 轮询 task 直到 succeeded、failed 或 canceled。连接失败与 5xx/429 已由 `HttpClient` 归类为 `Unavailable`；过了 `deadline`、轮询失败或等待被调用方丢弃时都尽力取消未完成的 task，调用方重投整批不会在队列里叠加同一批的旧 task。
pub(super) async fn wait_until(
    http: &HttpClient,
    task_uid: u64,
    deadline: Instant,
    operation: &'static str,
) -> Result<Outcome, SearchError> {
    let mut pending = Pending {
        http: Some(http.clone()),
        task_uid,
        operation,
    };
    let path = format!("tasks/{task_uid}");
    loop {
        let reply = http
            .json::<(), TaskStatus>(Method::GET, &path, None, operation)
            .await?;
        if let Some(outcome) = terminal(reply.ok(http, operation)?) {
            pending.http = None;
            return Ok(outcome);
        }
        // 取消请求途中被丢弃时由 `Pending` 在后台补发，重复取消无害。
        if Instant::now() >= deadline {
            cancel(http, task_uid, operation).await;
            pending.http = None;
            return Err(SearchError::Unavailable);
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// 终态 task 的结局，未到终态返回 `None`。
pub(crate) fn terminal(status: TaskStatus) -> Option<Outcome> {
    match status.status.as_str() {
        "succeeded" => Some(Outcome::Succeeded),
        // 被取消的 task 没有 error 对象，与文档内容无关，按瞬时失败交给调用方重试。
        "failed" | "canceled" => Some(Outcome::Failed(status.error.unwrap_or(TaskFailure {
            code: status.status,
            kind: "internal".to_owned(),
        }))),
        _ => None,
    }
}

/// 未到终态就被释放的等待在后台取消它的 task。
struct Pending {
    http: Option<HttpClient>,
    task_uid: u64,
    operation: &'static str,
}

impl Drop for Pending {
    fn drop(&mut self) {
        let Some(http) = self.http.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (task_uid, operation) = (self.task_uid, self.operation);
        runtime.spawn(async move { cancel(&http, task_uid, operation).await });
    }
}

/// 取消失败只记录：task 可能已经结束，或引擎此刻不可达，调用方照常重试。
async fn cancel(http: &HttpClient, task_uid: u64, operation: &'static str) {
    let path = format!("tasks/cancel?uids={task_uid}");
    let cancelled = http
        .json::<(), Value>(Method::POST, &path, None, operation)
        .await
        .and_then(|reply| reply.ok(http, operation));
    if let Err(error) = cancelled {
        static GATE: LogWindow = LogWindow::default_window();
        if let Some(suppressed) = GATE.admit_now() {
            tracing::warn!(
                error = %error,
                task_uid,
                operation,
                suppressed,
                "search engine task could not be cancelled after its wait ended unfinished"
            );
        }
    }
}
