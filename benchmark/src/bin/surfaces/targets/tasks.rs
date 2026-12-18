use super::support::{config_values, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::task::storage::TaskStoreError;
use kxed::task::{ResultReadError, TaskHandle, TaskOutcome, TaskService, TaskSubmitError};
use kxed_runtime::task::TaskSettings;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct S11Echo {
    sequence: u64,
}

#[task(max_input = 64, max_result = 64)]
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
            // 终态结果和幂等键保留到同一截止时间。每条结果都要留一个键，避免先耗尽幂等额度。
            let mut settings = TaskSettings::default();
            settings.concurrency = 16;
            settings.map_per_root_in_flight = 8;
            settings.result_items = 262_144;
            settings.idempotency_items = settings.result_items;
            settings.idempotency_key_bytes = settings.result_items * 64;
            settings.result_ttl = std::time::Duration::from_secs(1);
            let service = TaskService::new(settings).map_err(text)?;
            let ctx = kxed_bench::tasks::ctx(&service)?;
            target(
                ctx,
                Box::pin(async move { service.shutdown().await.map_err(text) }),
            )
        }
        other => Err(format!("S11 has no mode {other}")),
    }
}

/// 共享存储面：kxed 是 PostgreSQL，mysql 与 valkey 为另两种后端；每个 worker 用自己的 namespace，N 个进程只共享数据库实例，不互相领取。
pub(super) async fn setup_shared(mode: String) -> Result<Target, String> {
    let variable = match mode.as_str() {
        "kxed" => "KXED_BENCH_SURFACES_TASK_PG_URL",
        "mysql" => "KXED_BENCH_SURFACES_TASK_MYSQL_URL",
        "valkey" => "KXED_BENCH_SURFACES_TASK_VALKEY_URL",
        other => return Err(format!("S12 has no mode {other}")),
    };
    let url = std::env::var(variable).map_err(|_| format!("{variable} is not set"))?;
    start_app(&url, Some(format!("s12-{}", Uuid::new_v4().simple())), None).await
}

/// S12b：同一共享存储负载，后端为 TiDB；单独成面使过载与恢复以 TiDB 为容量基线判定。
pub(super) async fn setup_tidb(mode: String) -> Result<Target, String> {
    if mode != "kxed" {
        return Err(format!("S12b has no mode {mode}"));
    }
    let url = std::env::var("KXED_BENCH_SURFACES_TASK_TIDB_URL")
        .map_err(|_| "KXED_BENCH_SURFACES_TASK_TIDB_URL is not set".to_string())?;
    start_app(
        &url,
        Some(format!("s12b-{}", Uuid::new_v4().simple())),
        None,
    )
    .await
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
        .config(config_values(&overrides)?)
        .task_concurrency(16)
        .start()
        .await
        .map_err(text)?;
    target(
        running.app().clone(),
        Box::pin(async move {
            let stopped = running.shutdown().await.map_err(text);
            drop(storage);
            stopped
        }),
    )
}

fn target(ctx: AppCtx, stop: StopFuture) -> Result<Target, String> {
    Ok(Target::new(
        move || {
            let ctx = ctx.clone();
            Box::pin(async move { Ok(Box::new(Submitter::new(ctx)) as Box<dyn Client>) })
        },
        stop,
    ))
}

pub(super) struct Submitter {
    ctx: AppCtx,
    client: uuid::fmt::Simple,
    sequence: u64,
}

enum Submitted {
    Handle(TaskHandle<S11Echo>),
    Rejected,
}

impl Submitter {
    pub(super) fn new(ctx: AppCtx) -> Self {
        Self {
            ctx,
            client: Uuid::new_v4().simple(),
            sequence: 0,
        }
    }

    /// `Overloaded` 与准入拒绝都确定未写入，记为有界拒绝；`CommitUnknown` 用同一幂等键重提，收敛到同一条记录，耗时计入延迟。
    async fn submit(&self, sequence: u64) -> Result<Submitted, String> {
        let key = format!("s12-{}-{sequence}", self.client);
        let submit = async {
            loop {
                let submitted = self
                    .ctx
                    .submit(S11Echo { sequence })
                    .key(key.as_str())
                    .max_result(64)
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
                match handle.outcome().await {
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

impl Client for Submitter {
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

#[tokio::test]
async fn task_keys_distinguish_clients_and_sequences_but_preserve_retries() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let ctx = kxed_bench::tasks::ctx(&service).unwrap();
    let mut ids = std::collections::HashSet::new();
    for _ in 0..16 {
        let client = Submitter::new(ctx.clone());
        for sequence in 1..=4 {
            let submit = async || match client.submit(sequence).await.unwrap() {
                Submitted::Handle(handle) => handle.id(),
                Submitted::Rejected => panic!("unexpected admission rejection"),
            };
            let id = submit().await;
            assert!(ids.insert(id), "independent submissions reused {id}");
            assert_eq!(id, submit().await);
        }
    }
    service.shutdown().await.unwrap();
}
