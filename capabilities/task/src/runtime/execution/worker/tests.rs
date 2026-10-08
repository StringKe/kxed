use super::*;
use crate::runtime::{admit_encoded_root, EncodedRoot};
use crate::{
    InstalledTaskAdapter, InstanceTrigger, LocalCronPlacement, RetryPolicy, TaskOptions,
    TaskOrigin, TaskSettings, TaskSpec as _,
};
use bytes::Bytes;
use std::any::TypeId;
use std::sync::atomic::Ordering;

fn shared() -> Arc<RuntimeShared> {
    RuntimeShared::new(
        Arc::new(TaskSettings::default()),
        InstalledTaskAdapter::local().inner(),
        Arc::new(LocalCronPlacement),
        Default::default(),
    )
}

async fn admitted(shared: &Arc<RuntimeShared>, retry: RetryPolicy) -> (Arc<Entry>, WorkItem) {
    let registry = crate::registry::Registry::default();
    registry.register_normal::<RetryProbe>().unwrap();
    let runner = registry.runner::<RetryProbe>().unwrap();
    let root = EncodedRoot {
        fixed_id: None,
        kind: RetryProbe::KEY,
        identity: RetryProbe::IDENTITY,
        version: RetryProbe::VERSION,
        type_id: TypeId::of::<RetryProbe>(),
        payload: Bytes::new(),
        runner,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        scheduled: false,
        due: Instant::now(),
        deadline: None,
        context_deadline: None,
        options: TaskOptions::default().with_max_result(64).with_retry(retry),
        durable: None,
        attempt: 0,
        actor: kxed_core::audit::Actor::system(),
        trace: Default::default(),
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    let entry = admit_encoded_root(shared, root, deadline)
        .await
        .unwrap()
        .entry;
    let work = entry.take_ready_work().unwrap();
    (entry, work)
}

fn business_retry() -> RetryPolicy {
    RetryPolicy::fixed(3, Duration::from_millis(10))
        .unwrap()
        .with_retryable_failures(&[RetryableFailure::Business])
        .unwrap()
}

fn finish(shared: &RuntimeShared, entry: &Arc<Entry>, work: WorkItem, result: WorkerResult) {
    finish_worker(
        shared,
        WorkerDone {
            entry: entry.clone(),
            work,
            result,
        },
    );
}

/// 停机与 worker 结算竞争：持久 retry 已写入存储时，本地必须以交还租约收尾，不能落终态 Failed。
#[tokio::test]
async fn a_persisted_retry_is_not_settled_as_failed_by_a_concurrent_shutdown() {
    let shared = shared();
    let (entry, mut work) = admitted(&shared, business_retry()).await;
    work.retry_due = Some(Instant::now() + Duration::from_millis(10));
    shared.stopping.store(true, Ordering::Release);

    let error = Bytes::from_static(b"\"boom\"");
    finish(
        &shared,
        &entry,
        work,
        WorkerResult::Execution(Execution::Business(error)),
    );

    assert_eq!(entry.status(), TaskStatus::Cancelled);
    shared.expire_all();
}

#[tokio::test]
async fn the_default_fixed_policy_retries_an_attempt_that_did_not_run() {
    let shared = shared();
    let retry = RetryPolicy::fixed(3, Duration::from_millis(10)).unwrap();
    let (entry, work) = admitted(&shared, retry).await;
    finish(&shared, &entry, work, WorkerResult::NotExecuted);
    assert!(!entry.is_terminal());
    assert_ne!(entry.status(), TaskStatus::Failed);
    shared.expire_all();
}

#[tokio::test]
async fn the_default_fixed_policy_does_not_retry_an_unknown_outcome() {
    let shared = shared();
    let retry = RetryPolicy::fixed(3, Duration::from_millis(10)).unwrap();
    let (entry, work) = admitted(&shared, retry).await;
    finish(&shared, &entry, work, WorkerResult::Indeterminate);
    assert_eq!(entry.status(), TaskStatus::Failed);
    shared.expire_all();
}

#[tokio::test]
async fn a_permanent_business_error_is_not_retried() {
    let shared = shared();
    let (entry, work) = admitted(&shared, business_retry()).await;
    let error = Bytes::from(postcard::to_stdvec(&"fatal".to_owned()).unwrap());
    finish(
        &shared,
        &entry,
        work,
        WorkerResult::Execution(Execution::Business(error)),
    );
    assert_eq!(entry.status(), TaskStatus::Failed);
    shared.expire_all();
}

#[tokio::test]
async fn a_retryable_business_error_is_retried() {
    let shared = shared();
    let (entry, work) = admitted(&shared, business_retry()).await;
    let error = Bytes::from(postcard::to_stdvec(&"busy".to_owned()).unwrap());
    finish(
        &shared,
        &entry,
        work,
        WorkerResult::Execution(Execution::Business(error)),
    );
    assert!(!entry.is_terminal());
    shared.expire_all();
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct RetryProbe;

impl crate::TaskSpec for RetryProbe {
    type Output = ();
    type Error = String;
    const KEY: u64 = 45_102;
    const IDENTITY: &'static str = "test.worker-retry-probe";
    const VERSION: u32 = 1;
    const MODE: crate::TaskMode = crate::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl crate::NormalTask for RetryProbe {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        Err("boom".to_owned())
    }

    fn should_retry(error: &String) -> bool {
        error != "fatal"
    }
}
