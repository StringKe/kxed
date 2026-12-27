use crate::task::storage::{BeginWrite, SqlTaskStore, SqlTaskStoreConfig, TaskStore};
use crate::task::{
    DEFAULT_TASK_QUEUE, IdempotencyKey, NormalTask, QueueSettings, TaskCtx, TaskMode, TaskService,
    TaskSettings, TaskSpec, TaskStatus, TaskSubmitError, UniqueConflict,
};
use sea_orm::Database;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{sleep, timeout};

static RUNS: Mutex<Vec<(u32, u8)>> = Mutex::new(Vec::new());

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct InvoiceJob<const REPLACE: bool> {
    domain: u32,
    rev: u8,
}

impl<const REPLACE: bool> TaskSpec for InvoiceJob<REPLACE> {
    type Output = ();
    type Error = String;
    const KEY: u64 = 320_921;
    const NAME: &'static str = "test.k021.invoice";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 1024;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
    const UNIQUE: bool = true;
    const UNIQUE_CONFLICT: UniqueConflict = if REPLACE {
        UniqueConflict::Replace
    } else {
        UniqueConflict::Keep
    };

    fn unique_key(&self) -> Option<String> {
        Some(format!("invoice-{}", self.domain))
    }
}

impl<const REPLACE: bool> NormalTask for InvoiceJob<REPLACE> {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        RUNS.lock().unwrap().push((self.domain, self.rev));
        Ok(())
    }
}

async fn setup_store(dir: &tempfile::TempDir) -> (String, Arc<SqlTaskStore>) {
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("k021.db").display());
    let config = SqlTaskStoreConfig {
        url: url.clone().into(),
        namespace: "k021".into(),
        ..Default::default()
    };
    let store = Arc::new(SqlTaskStore::connect(&config).await.unwrap());
    (url, store)
}

async fn paused_service<const R: bool>(store: Arc<dyn TaskStore>) -> TaskService {
    let settings = TaskSettings {
        queues: vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 1).with_consume(false)],
        ..Default::default()
    };
    let service = TaskService::with_storage(settings, Default::default(), store)
        .await
        .unwrap();
    service.register_normal::<InvoiceJob<R>>().unwrap();
    service
}

const DRAIN_LIMIT: Duration = Duration::from_secs(5);

async fn drain_all<const R: bool>(service: &TaskService, store: Arc<dyn TaskStore>) {
    let consumer = TaskService::with_storage(TaskSettings::default(), Default::default(), store)
        .await
        .unwrap();
    consumer.register_normal::<InvoiceJob<R>>().unwrap();
    timeout(DRAIN_LIMIT, async {
        while service
            .backlog()
            .await
            .unwrap()
            .iter()
            .any(|b| b.unfinished > 0)
        {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    consumer.shutdown().await.unwrap();
}

#[tokio::test]
async fn idempotency_takes_precedence_over_unique_replace_and_keep() {
    let dir = tempfile::tempdir().unwrap();
    let (_url, store) = setup_store(&dir).await;
    let service = paused_service::<true>(store.clone()).await;

    // 1. Replace 原样重发：返回原句柄，不取消原任务
    let a = service
        .submit(InvoiceJob::<true> {
            domain: 101,
            rev: 1,
        })
        .key("req-101-a")
        .unique_until_started("invoice-101")
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    let retry_a = service
        .submit(InvoiceJob::<true> {
            domain: 101,
            rev: 1,
        })
        .key("req-101-a")
        .unique_until_started("invoice-101")
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    assert_eq!(retry_a.id(), a.id());
    assert_eq!(a.status().await.unwrap(), TaskStatus::Queued);

    // 2. Replace 迟到重发：A 被 B 替换后重发 A，返回原 A，B 保持 Queued
    let old_a = service
        .submit(InvoiceJob::<true> {
            domain: 102,
            rev: 1,
        })
        .key("req-102-a")
        .unique_until_started("invoice-102")
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    let new_b = service
        .submit(InvoiceJob::<true> {
            domain: 102,
            rev: 2,
        })
        .key("req-102-b")
        .unique_until_started("invoice-102")
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    assert_eq!(old_a.status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(new_b.status().await.unwrap(), TaskStatus::Queued);
    let late_a = service
        .submit(InvoiceJob::<true> {
            domain: 102,
            rev: 1,
        })
        .key("req-102-a")
        .unique_until_started("invoice-102")
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();
    assert_eq!(late_a.id(), old_a.id());
    assert_eq!(new_b.status().await.unwrap(), TaskStatus::Queued);

    // 3. Replace 同幂等键异内容冲突：拒绝且原任务不受影响
    let conflict = service
        .submit(InvoiceJob::<true> {
            domain: 101,
            rev: 2,
        })
        .key("req-101-a")
        .unique_until_started("invoice-101")
        .unique_on_conflict(UniqueConflict::Replace)
        .await;
    assert!(matches!(
        conflict,
        Err(TaskSubmitError::IdempotencyConflict)
    ));
    assert_eq!(a.status().await.unwrap(), TaskStatus::Queued);

    drain_all::<true>(&service, store).await;
    let runs_101: Vec<u8> = RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| *d == 101)
        .map(|(_, r)| *r)
        .collect();
    let runs_102: Vec<u8> = RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| *d == 102)
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(runs_101, vec![1]);
    assert_eq!(runs_102, vec![2]);
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn keep_conflict_batch_rolls_back_all_rows_and_preserves_original() {
    let dir = tempfile::tempdir().unwrap();
    let (_url, store) = setup_store(&dir).await;
    let service = paused_service::<false>(store.clone()).await;

    let first = service
        .submit(InvoiceJob::<false> {
            domain: 201,
            rev: 1,
        })
        .key("req-201-a")
        .unique_until_started("invoice-201")
        .unique_on_conflict(UniqueConflict::Keep)
        .await
        .unwrap();
    let batch = service
        .submit_keyed([
            (
                InvoiceJob::<false> {
                    domain: 299,
                    rev: 9,
                },
                IdempotencyKey::new("sentinel-299").unwrap(),
            ),
            (
                InvoiceJob::<false> {
                    domain: 201,
                    rev: 2,
                },
                IdempotencyKey::new("req-201-a").unwrap(),
            ),
        ])
        .await;
    assert!(matches!(batch, Err(TaskSubmitError::IdempotencyConflict)));
    assert_eq!(first.status().await.unwrap(), TaskStatus::Queued);

    drain_all::<false>(&service, store).await;
    let runs_201: Vec<u8> = RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| *d == 201)
        .map(|(_, r)| *r)
        .collect();
    let runs_299: Vec<u8> = RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| *d == 299)
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(runs_201, vec![1]);
    assert!(runs_299.is_empty());
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn within_transaction_conflict_commit_and_rollback_preserve_original() {
    let dir = tempfile::tempdir().unwrap();
    let (url, store) = setup_store(&dir).await;
    let db = Database::connect(url).await.unwrap();
    let service = paused_service::<true>(store.clone()).await;

    let orig = service
        .submit(InvoiceJob::<true> {
            domain: 301,
            rev: 1,
        })
        .key("req-301-a")
        .unique_until_finished("invoice-301")
        .unique_on_conflict(UniqueConflict::Replace)
        .await
        .unwrap();

    // 捕获冲突后继续提交外层事务：原任务不得被取消
    let tx = db.begin_write().await.unwrap();
    let err = service
        .submit(InvoiceJob::<true> {
            domain: 301,
            rev: 2,
        })
        .key("req-301-a")
        .unique_until_finished("invoice-301")
        .unique_on_conflict(UniqueConflict::Replace)
        .within(&tx)
        .await;
    assert!(matches!(err, Err(TaskSubmitError::IdempotencyConflict)));
    tx.commit().await.unwrap();
    assert_eq!(orig.status().await.unwrap(), TaskStatus::Queued);

    // 捕获冲突后回滚外层事务：原任务同样完好
    let tx = db.begin_write().await.unwrap();
    let err = service
        .submit(InvoiceJob::<true> {
            domain: 301,
            rev: 3,
        })
        .key("req-301-a")
        .unique_until_finished("invoice-301")
        .unique_on_conflict(UniqueConflict::Replace)
        .within(&tx)
        .await;
    assert!(matches!(err, Err(TaskSubmitError::IdempotencyConflict)));
    tx.rollback().await.unwrap();
    assert_eq!(orig.status().await.unwrap(), TaskStatus::Queued);

    // 事务内原样重发：返回原句柄且不取消原任务
    let tx = db.begin_write().await.unwrap();
    let same = service
        .submit(InvoiceJob::<true> {
            domain: 301,
            rev: 1,
        })
        .key("req-301-a")
        .unique_until_finished("invoice-301")
        .unique_on_conflict(UniqueConflict::Replace)
        .within(&tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(same.id(), orig.id());
    assert_eq!(orig.status().await.unwrap(), TaskStatus::Queued);

    drain_all::<true>(&service, store).await;
    let runs_301: Vec<u8> = RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|(d, _)| *d == 301)
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(runs_301, vec![1]);
    service.shutdown().await.unwrap();
}
