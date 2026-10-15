//! 互斥键经持久存储的端到端行为：同键的 Task 逐条执行，`Skip` 的后来者被取消而不运行，声明的键随记录落库；
//! 提交处的显式方法把互斥处置与唯一阶段改回与声明相反的一档。

use crate::storage::{Exclusive, ExclusiveMode, SqlTaskStore, SqlTaskStoreConfig, TaskStore};
use crate::UniquePolicy;
use crate::{NormalTask, TaskCtx, TaskMode, TaskOutcome, TaskService, TaskSettings, TaskSpec};
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Semaphore;

static STARTED: AtomicUsize = AtomicUsize::new(0);
static GATE: Semaphore = Semaphore::const_new(0);

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Gated;

impl TaskSpec for Gated {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_491;
    const NAME: &'static str = "test.exclusive.gated";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Gated {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        STARTED.fetch_add(1, Ordering::AcqRel);
        let permit = GATE.acquire().await.map_err(|error| error.to_string())?;
        permit.forget();
        Ok(())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Declared {
    account: u32,
}

impl TaskSpec for Declared {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_492;
    const NAME: &'static str = "test.exclusive.declared";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const EXCLUSIVE_MODE: ExclusiveMode = ExclusiveMode::Skip;

    fn exclusive_key(&self) -> Option<String> {
        Some(format!("account:{}", self.account))
    }
}

impl NormalTask for Declared {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct UntilStarted {
    order: u32,
}

impl TaskSpec for UntilStarted {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_493;
    const NAME: &'static str = "test.unique.until_started";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const UNIQUE: bool = true;
    const UNIQUE_POLICY: UniquePolicy = UniquePolicy::UntilStarted;

    fn unique_key(&self) -> Option<String> {
        Some(format!("order:{}", self.order))
    }
}

impl NormalTask for UntilStarted {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

async fn open(directory: &tempfile::TempDir) -> (TaskService, SqlTaskStore) {
    let file = directory.path().join("tasks.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", file.display()).into(),
        ..SqlTaskStoreConfig::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let (settings, state) = (TaskSettings::default(), Default::default());
    let service = TaskService::with_sql_storage(settings, state, store.clone());
    (service.await.unwrap(), store)
}

async fn started(count: usize) {
    let wait = async {
        while STARTED.load(Ordering::Acquire) < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(EVENT_LIMIT, wait)
        .await
        .expect("the exclusive Task did not start");
}

/// `Skip` 的后来者结算为取消时，排队的那一条仍未开始：它的结算是「同键只有一条在执行」的因果见证。
#[tokio::test]
async fn tasks_sharing_an_exclusive_key_run_one_at_a_time() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store) = open(&directory).await;
    service.register_normal::<Gated>().unwrap();
    let first = service.submit(Gated).exclusive("ledger").await.unwrap();
    let second = service.submit(Gated).exclusive("ledger").await.unwrap();
    started(1).await;
    let skipped = service
        .submit(Gated)
        .exclusive_or_skip("ledger")
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, skipped.outcome())
        .await
        .unwrap();
    assert!(matches!(outcome.as_deref(), Ok(TaskOutcome::Cancelled)));
    assert_eq!(STARTED.load(Ordering::Acquire), 1);
    GATE.add_permits(1);
    started(2).await;
    GATE.add_permits(1);
    for handle in [first, second] {
        tokio::time::timeout(EVENT_LIMIT, handle.output())
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(STARTED.load(Ordering::Acquire), 2);
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}

/// 声明的键与处置随记录落库；提交处 `.exclusive(k)` 只换键、沿用声明的 `Skip`，`.exclusive_or_skip(k)` 同样是 `Skip`，
/// `.exclusive_queued(k)` 改回 `Queue`。
#[tokio::test]
async fn a_declared_exclusive_key_is_stored_and_the_submit_site_replaces_only_the_key() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store) = open(&directory).await;
    service.register_normal::<Declared>().unwrap();
    let task = || {
        service
            .submit(Declared { account: 7 })
            .after(UNTESTED_LEASE)
    };
    let declared = task().await.unwrap();
    let rekeyed = task().exclusive("batch").await.unwrap();
    let skipped = task().exclusive_or_skip("nightly").await.unwrap();
    let queued = task().exclusive_queued("hourly").await.unwrap();
    let stored = async |handle: crate::TaskHandle<Declared>| {
        let record = store.get(handle.id()).await.unwrap();
        record.unwrap().admission.exclusive
    };
    let exclusive = |key: &str, mode| Some(Exclusive::new(key, mode).unwrap());
    assert_eq!(
        stored(declared).await,
        exclusive("account:7", ExclusiveMode::Skip)
    );
    assert_eq!(
        stored(rekeyed).await,
        exclusive("batch", ExclusiveMode::Skip)
    );
    assert_eq!(
        stored(skipped).await,
        exclusive("nightly", ExclusiveMode::Skip)
    );
    assert_eq!(
        stored(queued).await,
        exclusive("hourly", ExclusiveMode::Queue)
    );
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}

/// 声明 `unique_until = "started"` 的 Task：`.unique(k)` 沿用 `UntilStarted`，`.unique_until_finished(k)` 改回挡到结束。
#[tokio::test]
async fn the_submit_site_can_restore_the_unique_stage_the_declaration_changed() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store) = open(&directory).await;
    service.register_normal::<UntilStarted>().unwrap();
    let task = |order| service.submit(UntilStarted { order }).after(UNTESTED_LEASE);
    let declared = task(1).await.unwrap();
    let rekeyed = task(1).unique("batch").await.unwrap();
    let finished = task(1).unique_until_finished("nightly").await.unwrap();
    let stored = async |handle: crate::TaskHandle<UntilStarted>| {
        let record = store.get(handle.id()).await.unwrap();
        record.unwrap().admission.unique.map(|unique| unique.policy)
    };
    assert_eq!(stored(declared).await, Some(UniquePolicy::UntilStarted));
    assert_eq!(stored(rekeyed).await, Some(UniquePolicy::UntilStarted));
    assert_eq!(stored(finished).await, Some(UniquePolicy::UntilFinished));
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}
