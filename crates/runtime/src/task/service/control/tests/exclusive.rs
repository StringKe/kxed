//! 互斥键经持久存储的端到端行为：同键的 Task 逐条执行，`Skip` 的后来者被取消而不运行，声明的键随记录落库；提交处的显式方法把互斥处置与唯一阶段改回与声明相反的一档。

use crate::task::storage::{
    Exclusive, ExclusivePolicy, SqlTaskStore, SqlTaskStoreConfig, TaskStore,
};
use crate::task::{
    NormalTask, TaskCtx, TaskMode, TaskOptionsError, TaskOutcome, TaskService, TaskSettings,
    TaskSpec, TaskStatus, TaskSubmitError, UniqueConflict, UniquePolicy,
};
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Semaphore;

static STARTED: AtomicUsize = AtomicUsize::new(0);
static GATE: Semaphore = Semaphore::const_new(0);
static UNIQUE_STARTED: AtomicUsize = AtomicUsize::new(0);
static UNIQUE_GATE: Semaphore = Semaphore::const_new(0);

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
    const EXCLUSIVE_POLICY: ExclusivePolicy = ExclusivePolicy::Skip;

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
        UNIQUE_STARTED.fetch_add(1, Ordering::AcqRel);
        let permit = UNIQUE_GATE
            .acquire()
            .await
            .map_err(|error| error.to_string())?;
        permit.forget();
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

async fn started(counter: &AtomicUsize, count: usize) {
    let wait = async {
        while counter.load(Ordering::Acquire) < count {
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
    started(&STARTED, 1).await;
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
    started(&STARTED, 2).await;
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

/// 声明的键与处置随记录落库；提交处 `.exclusive(k)` 只换键、沿用声明的 `Skip`，`.exclusive_or_skip(k)` 同样是 `Skip`，`.exclusive_or_queue(k)` 改回 `Queue`。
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
    let queued = task().exclusive_or_queue("hourly").await.unwrap();
    let stored = async |handle: crate::task::TaskHandle<Declared>| {
        let record = store.get(handle.id()).await.unwrap();
        record.unwrap().admission.exclusive
    };
    let exclusive = |key: &str, policy| Some(Exclusive::new(key, policy).unwrap());
    assert_eq!(
        stored(declared).await,
        exclusive("account:7", ExclusivePolicy::Skip)
    );
    assert_eq!(
        stored(rekeyed).await,
        exclusive("batch", ExclusivePolicy::Skip)
    );
    assert_eq!(
        stored(skipped).await,
        exclusive("nightly", ExclusivePolicy::Skip)
    );
    assert_eq!(
        stored(queued).await,
        exclusive("hourly", ExclusivePolicy::Queue)
    );
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}

/// 声明 `unique_until = "started"` 的 Task：持有者开始执行后，声明的键与 `.unique(k)` 都放行同键新提交，`.unique_until_finished(k)` 仍返回执行中的那一条。
#[tokio::test]
async fn the_submit_site_can_restore_the_unique_stage_the_declaration_changed() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store) = open(&directory).await;
    service.register_normal::<UntilStarted>().unwrap();
    let task = |order| service.submit(UntilStarted { order });
    let declared = task(1).await.unwrap();
    let rekeyed = task(2).unique("batch").await.unwrap();
    let finished = task(3).unique_until_finished("nightly").await.unwrap();
    started(&UNIQUE_STARTED, 3).await;
    let again = task(1).await.unwrap();
    let rekeyed_again = task(4).unique("batch").await.unwrap();
    let finished_again = task(5).unique_until_finished("nightly").await.unwrap();
    assert_ne!(again.id(), declared.id());
    assert_ne!(rekeyed_again.id(), rekeyed.id());
    assert_eq!(finished_again.id(), finished.id());
    UNIQUE_GATE.add_permits(5);
    for handle in [declared, rekeyed, finished, again, rekeyed_again] {
        tokio::time::timeout(EVENT_LIMIT, handle.output())
            .await
            .unwrap()
            .unwrap();
    }
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Replaceable {
    order: u32,
}

impl TaskSpec for Replaceable {
    type Output = ();
    type Error = String;
    const KEY: u64 = 44_494;
    const NAME: &'static str = "test.unique.replaceable";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
    const UNIQUE: bool = true;
    const UNIQUE_PERIOD: Option<Duration> = Some(Duration::from_secs(3600));
    const UNIQUE_CONFLICT: UniqueConflict = UniqueConflict::Replace;

    fn unique_key(&self) -> Option<String> {
        Some(format!("order:{}", self.order))
    }
}

impl NormalTask for Replaceable {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

/// 声明 `unique_on_conflict = "replace"` 的任务：同键重复提交会取消尚未启动的前序持有记录；提交期可覆盖为 `Keep` 并校验 `unique_period` 边界。
#[tokio::test]
async fn a_declared_replace_cancels_the_pending_holder_and_the_submit_site_can_keep_it() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store) = open(&directory).await;
    service.register_normal::<Replaceable>().unwrap();
    let task = |order| service.submit(Replaceable { order }).after(UNTESTED_LEASE);
    let first = task(1).await.unwrap();
    let second = task(1).await.unwrap();
    assert_ne!(second.id(), first.id());
    assert_eq!(first.status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(second.status().await.unwrap(), TaskStatus::Scheduled);
    let kept = task(1)
        .unique_on_conflict(UniqueConflict::Keep)
        .await
        .unwrap();
    assert_eq!(kept.id(), second.id());
    let invalid = task(1).unique_period(Duration::ZERO).await;
    assert!(matches!(
        invalid,
        Err(TaskSubmitError::InvalidOptions(
            TaskOptionsError::InvalidUniquePeriod
        ))
    ));
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}
