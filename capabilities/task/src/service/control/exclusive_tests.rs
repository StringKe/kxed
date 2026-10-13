//! 互斥键经持久存储的端到端行为：同键的 Task 逐条执行，`Skip` 的后来者被取消而不运行，声明的键随记录落库。

use crate::storage::{Exclusive, ExclusiveMode, SqlTaskStore, SqlTaskStoreConfig, TaskStore};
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

    fn exclusive_key(&self) -> Option<String> {
        Some(format!("account:{}", self.account))
    }
}

impl NormalTask for Declared {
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
    let submit = |mode| service.submit(Gated).exclusive("ledger", mode);
    let first = submit(ExclusiveMode::Queue).await.unwrap();
    let second = submit(ExclusiveMode::Queue).await.unwrap();
    started(1).await;
    let skipped = submit(ExclusiveMode::Skip).await.unwrap();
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

#[tokio::test]
async fn a_declared_exclusive_key_is_stored_and_the_submit_site_overrides_it() {
    let directory = tempfile::tempdir().unwrap();
    let (service, store) = open(&directory).await;
    service.register_normal::<Declared>().unwrap();
    let task = || {
        service
            .submit(Declared { account: 7 })
            .after(UNTESTED_LEASE)
    };
    let declared = task().await.unwrap();
    let overridden = task()
        .exclusive("batch", ExclusiveMode::Skip)
        .await
        .unwrap();
    let declared = store.get(declared.id()).await.unwrap().unwrap();
    assert_eq!(
        declared.admission.exclusive,
        Some(Exclusive::new("account:7", ExclusiveMode::Queue).unwrap())
    );
    let overridden = store.get(overridden.id()).await.unwrap().unwrap();
    assert_eq!(
        overridden.admission.exclusive,
        Some(Exclusive::new("batch", ExclusiveMode::Skip).unwrap())
    );
    service.shutdown().await.unwrap();
    store.close().await.unwrap();
}
