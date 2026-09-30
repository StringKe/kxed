use crate::http::HttpClient;
use crate::SearchError;
use reqwest::Method;
use serde::Deserialize;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Deserialize)]
pub(super) struct TaskHandle {
    #[serde(rename = "taskUid")]
    pub(super) task_uid: u64,
}

#[derive(Deserialize)]
struct TaskStatus {
    status: String,
    #[serde(default)]
    error: Option<TaskFailure>,
}

#[derive(Clone, Deserialize)]
pub(super) struct TaskFailure {
    pub(super) code: String,
    pub(super) message: String,
    #[serde(default, rename = "type")]
    pub(super) kind: String,
}

impl TaskFailure {
    /// `internal` 与 `system` 是机器、磁盘或容量问题，与文档内容无关，整批稍后重试。
    pub(super) fn transient(&self) -> bool {
        matches!(self.kind.as_str(), "internal" | "system")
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

/// 最近一次未失败的 `alias` 与 `physical` 互换 task。物理索引名带时间戳、只互换一次，
/// 找到即说明此前的调用已提交互换，重复提交会把旧数据换回别名。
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

pub(super) enum Outcome {
    Succeeded,
    Failed(TaskFailure),
}

/// 轮询 task 直到 succeeded、failed 或 canceled。连接失败与 5xx/429 已由 `HttpClient` 归类为
/// `Unavailable`；轮询超过 `timeout` 仍未完成也按 `Unavailable` 处理，调用方据此决定是否重试整批。
pub(super) async fn wait(
    http: &HttpClient,
    task_uid: u64,
    timeout: Duration,
    operation: &'static str,
) -> Result<Outcome, SearchError> {
    let deadline = Instant::now() + timeout;
    let path = format!("tasks/{task_uid}");
    loop {
        let reply = http
            .json::<(), TaskStatus>(Method::GET, &path, None, operation)
            .await?;
        let status = reply.ok(http, operation)?;
        match status.status.as_str() {
            "succeeded" => return Ok(Outcome::Succeeded),
            // 被取消的 task 没有 error 对象，与文档内容无关，按瞬时失败交给调用方重试。
            "failed" | "canceled" => {
                return Ok(Outcome::Failed(status.error.unwrap_or(TaskFailure {
                    code: "unknown".to_owned(),
                    message: format!("{operation} task {task_uid} {}", status.status),
                    kind: "internal".to_owned(),
                })))
            }
            _ if Instant::now() >= deadline => return Err(SearchError::Unavailable),
            _ => tokio::time::sleep(POLL_INTERVAL).await,
        }
    }
}
