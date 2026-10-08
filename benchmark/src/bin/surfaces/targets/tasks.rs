use super::support::{runtime_config_values, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::task::storage::TaskStoreError;
use kxed::{task, IdempotencyKey, ResultReadError, TaskSettings, TaskSubmitError};
use kxed::{InstanceTrigger, TaskHandle, TaskService};
use std::sync::Arc;

#[task(mode = "normal", output = u64, error = String, max_input = 64, max_result = 64)]
struct S11Echo {
    sequence: u64,
}

impl NormalTask for S11Echo {
    async fn run(self, _: &TaskCtx) -> std::result::Result<u64, String> {
        Ok(self.sequence)
    }
}

/// kxed 模式是默认 assembly 的 SQLite 文件持久化（WAL、synchronous=FULL，与 F1d 相同）；memory 模式是显式内存 TaskService（F1），差值是一次持久提交与结果落盘的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    match mode.as_str() {
        "kxed" => {
            let storage = tempfile::tempdir().map_err(text)?;
            let url = format!(
                "sqlite://{}?mode=rwc",
                storage.path().join("tasks.sqlite").display()
            );
            start_app(&url, None, Some(storage)).await
        }
        "memory" => {
            // 内存模式把终态结果留到 result_ttl，持续吞吐上限是 result_items / result_ttl；按 F1 的 16384 条与默认 5m 会在约 0.2s 后全部 AdmissionTimeout。
            let mut settings = TaskSettings::default();
            settings.running_concurrency = 16;
            settings.graph_per_root_in_flight = 8;
            settings.result_items = 262_144;
            settings.result_ttl = std::time::Duration::from_secs(1);
            let service = Arc::new(TaskService::new(settings).map_err(text)?);
            let stop = service.clone();
            target(
                service,
                Box::pin(async move { stop.shutdown().await.map_err(text) }),
            )
        }
        other => Err(format!("S11 has no mode {other}")),
    }
}

/// 共享存储面：kxed 是 PostgreSQL，mysql 与 valkey 为另两种后端；每个 worker 用自己的 namespace，N 个进程只共享数据库实例，不互相领取。
pub(super) async fn setup_shared(mode: String) -> Result<Target, String> {
    let variable = match mode.as_str() {
        "kxed" => "KXED_SURFACES_TASK_PG_URL",
        "mysql" => "KXED_SURFACES_TASK_MYSQL_URL",
        "valkey" => "KXED_SURFACES_TASK_VALKEY_URL",
        other => return Err(format!("S12 has no mode {other}")),
    };
    let url = std::env::var(variable).map_err(|_| format!("{variable} is not set"))?;
    start_app(&url, Some(format!("s12-{}", std::process::id())), None).await
}

/// S12b：同一共享存储负载，后端为 TiDB；单独成面使过载与恢复以 TiDB 为容量基线判定。
pub(super) async fn setup_tidb(mode: String) -> Result<Target, String> {
    if mode != "kxed" {
        return Err(format!("S12b has no mode {mode}"));
    }
    let url = std::env::var("KXED_SURFACES_TASK_TIDB_URL")
        .map_err(|_| "KXED_SURFACES_TASK_TIDB_URL is not set".to_string())?;
    start_app(&url, Some(format!("s12b-{}", std::process::id())), None).await
}

async fn start_app(
    url: &str,
    namespace: Option<String>,
    storage: Option<tempfile::TempDir>,
) -> Result<Target, String> {
    let mut overrides = vec![
        ("tasks.storage.url", json!(url)),
        ("tasks.concurrency", json!(16)),
        ("tasks.map.per_root_in_flight", json!(8)),
        ("tasks.results.items", json!(16_384)),
    ];
    if let Some(namespace) = namespace {
        overrides.push(("tasks.storage.namespace", json!(namespace)));
    }
    let running = App::new()
        .runtime_config(runtime_config_values(&overrides)?)
        .task_concurrency(16)
        .start()
        .await
        .map_err(text)?;
    let service = running
        .state::<TaskService>()
        .ok_or("TaskService missing from default assembly")?;
    target(
        service,
        Box::pin(async move {
            let stopped = running.shutdown().await.map_err(text);
            drop(storage);
            stopped
        }),
    )
}

fn target(service: Arc<TaskService>, stop: StopFuture) -> Result<Target, String> {
    let options = TaskOptions::default().with_max_result(64);
    Ok(Target::new(
        move || {
            let (service, options) = (service.clone(), options.clone());
            Box::pin(async move {
                Ok(Box::new(Submit {
                    service,
                    options,
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

struct Submit {
    service: Arc<TaskService>,
    options: TaskOptions,
    sequence: u64,
}

enum Submitted {
    Handle(TaskHandle<S11Echo>),
    Rejected,
}

impl Submit {
    /// `Overloaded` 与准入拒绝都确定未写入，记为有界拒绝；`CommitUnknown` 用同一幂等键重提，收敛到同一条记录，耗时计入延迟。
    async fn submit(&self, sequence: u64) -> Result<Submitted, String> {
        let key =
            IdempotencyKey::new(format!("s12-{}-{sequence}", std::process::id())).map_err(text)?;
        let options = self.options.clone().with_idempotency_key(key);
        let submit = async {
            loop {
                let submitted = self
                    .service
                    .submit(S11Echo { sequence }, InstanceTrigger::Now, options.clone())
                    .await;
                return match submitted {
                    Ok(handle) => Ok(Submitted::Handle(handle)),
                    Err(
                        TaskSubmitError::AdmissionTimeout
                        | TaskSubmitError::ResultsFull
                        | TaskSubmitError::Storage(TaskStoreError::Overloaded),
                    ) => Ok(Submitted::Rejected),
                    Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(_))) => continue,
                    Err(error) => Err(format!("submit {sequence}: {error}")),
                };
            }
        };
        tokio::time::timeout(IO_LIMIT, submit)
            .await
            .map_err(|_| format!("submit {sequence} stayed CommitUnknown for {IO_LIMIT:?}"))?
    }

    /// 结果读取遇到 `Overloaded` 时语句没有发出，在同一上限内重读；`Unavailable` 仍是错误。
    async fn result(
        handle: &TaskHandle<S11Echo>,
        sequence: u64,
    ) -> Result<Arc<TaskOutcome<u64, String>>, String> {
        let read = async {
            loop {
                match handle.result().await {
                    Err(ResultReadError::Storage(TaskStoreError::Overloaded)) => {}
                    other => return other,
                }
            }
        };
        tokio::time::timeout(IO_LIMIT, read)
            .await
            .map_err(|_| format!("Task {sequence} result timed out"))?
            .map_err(|error| format!("Task {sequence} result: {error}"))
    }
}

impl Client for Submit {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            let handle = match self.submit(sequence).await? {
                Submitted::Handle(handle) => handle,
                Submitted::Rejected => return Ok(Outcome::Rejected),
            };
            let outcome = Self::result(&handle, sequence).await?;
            match outcome.as_ref() {
                TaskOutcome::Succeeded(value) if *value == sequence => Ok(Outcome::Accepted),
                other => Err(format!("Task {sequence} finished as {other:?}")),
            }
        })
    }
}
