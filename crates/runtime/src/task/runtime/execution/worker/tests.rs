use super::*;
use crate::task::codec::encode_payload;
use crate::task::runtime::{admit_encoded_root, EncodedRoot, RuntimeShared};
use crate::task::{
    InstalledTaskAdapter, InstanceTrigger, LocalCronPlacement, RetryPolicy, TaskOptions,
    TaskOrigin, TaskSettings, TaskStatus,
};
use bytes::Bytes;
use kxed_core::CallFailure;
use std::any::TypeId;
use std::sync::atomic::Ordering;

fn shared() -> Arc<RuntimeShared> {
    shared_with(TaskSettings::default())
}

pub(super) fn shared_with(settings: TaskSettings) -> Arc<RuntimeShared> {
    RuntimeShared::new(
        Arc::new(settings),
        InstalledTaskAdapter::local().inner(),
        Arc::new(LocalCronPlacement),
        Default::default(),
    )
}

async fn admitted(shared: &Arc<RuntimeShared>, retry: RetryPolicy) -> (Arc<Entry>, WorkItem) {
    admitted_as::<RetryProbe>(shared, retry).await
}

pub(super) async fn admitted_as<T: crate::task::NormalTask>(
    shared: &Arc<RuntimeShared>,
    retry: RetryPolicy,
) -> (Arc<Entry>, WorkItem) {
    let registry = crate::task::registry::Registry::default();
    registry.register_normal::<T>().unwrap();
    let runner = registry.runner::<T>().unwrap();
    let root = EncodedRoot {
        fixed_id: None,
        kind: T::KEY,
        name: T::NAME,
        version: T::VERSION,
        type_id: TypeId::of::<T>(),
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
    let deadline = Instant::now() + kxed_core::testing::UNTESTED_DEADLINE;
    let entry = admit_encoded_root(shared, root, deadline)
        .await
        .unwrap()
        .entry;
    let work = entry.take_ready_work().unwrap();
    (entry, work)
}

fn fixed() -> RetryPolicy {
    RetryPolicy::fixed(3, Duration::from_millis(10))
}

fn business(message: &str) -> WorkerResult {
    let error = encode_payload(&ProbeError(message.to_owned()), 64).unwrap();
    WorkerResult::Execution(Execution::Business(error))
}

fn finish(shared: &RuntimeShared, entry: &Arc<Entry>, work: WorkItem, result: WorkerResult) {
    finish_worker(
        shared,
        WorkerDone {
            entry: entry.clone(),
            work,
            result,
            ran: None,
        },
    );
}

async fn retried(retry: RetryPolicy, result: WorkerResult) -> bool {
    let shared = shared();
    let (entry, work) = admitted(&shared, retry).await;
    finish(&shared, &entry, work, result);
    let retried = !entry.is_terminal();
    shared.expire_all();
    retried
}

/// 停机与 worker 结算竞争：持久 retry 已写入存储时，本地必须以交还租约收尾，不能落终态 Failed。
#[tokio::test]
async fn a_persisted_retry_is_not_settled_as_failed_by_a_concurrent_shutdown() {
    let shared = shared();
    let (entry, mut work) = admitted(&shared, fixed().idempotent()).await;
    work.retry_due = Some(Instant::now() + Duration::from_millis(10));
    shared.stopping.store(true, Ordering::Release);
    finish(&shared, &entry, work, business("busy"));
    assert_eq!(entry.status(), TaskStatus::Cancelled);
    shared.expire_all();
}

#[tokio::test]
async fn the_default_tier_retries_only_attempts_that_did_not_run() {
    assert!(retried(fixed(), WorkerResult::NotExecuted).await);
    assert!(retried(fixed(), WorkerResult::Execution(Execution::InputUnreadable)).await);
    assert!(!retried(fixed(), WorkerResult::Indeterminate).await);
    assert!(!retried(fixed(), WorkerResult::Panic(CaughtPanic::default())).await);
    assert!(!retried(fixed(), WorkerResult::AttemptTimeout).await);
    assert!(!retried(fixed(), business("busy")).await);
}

#[tokio::test]
async fn the_idempotent_tier_also_retries_unknown_outcomes() {
    let idempotent = fixed().idempotent();
    assert!(retried(idempotent, WorkerResult::Indeterminate).await);
    assert!(retried(idempotent, WorkerResult::Panic(CaughtPanic::default())).await);
    assert!(retried(idempotent, WorkerResult::AttemptTimeout).await);
    assert!(retried(idempotent, business("busy")).await);
}

#[tokio::test]
async fn settled_failures_are_never_retried() {
    let idempotent = fixed().idempotent();
    assert!(!retried(idempotent, business("fatal")).await);
    assert!(!retried(idempotent, WorkerResult::Execution(Execution::Codec)).await);
}

#[tokio::test]
async fn an_input_that_never_decodes_settles_as_codec_after_the_last_attempt() {
    let shared = shared();
    let (entry, work) = admitted(&shared, RetryPolicy::none()).await;
    finish(
        &shared,
        &entry,
        work,
        WorkerResult::Execution(Execution::InputUnreadable),
    );
    assert_eq!(entry.status(), TaskStatus::Failed);
    shared.expire_all();
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ProbeError(String);

impl std::fmt::Display for ProbeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ProbeError {}

impl CallFailure for ProbeError {
    fn code(&self) -> &'static str {
        "probe"
    }

    fn class(&self) -> FailureClass {
        if self.0 == "fatal" {
            FailureClass::Settled
        } else {
            FailureClass::Indeterminate
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct RetryProbe;

impl crate::task::TaskSpec for RetryProbe {
    type Output = ();
    type Error = ProbeError;
    const KEY: u64 = 45_102;
    const NAME: &'static str = "test.worker-retry-probe";
    const MODE: crate::task::TaskMode = crate::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;

    fn call_failure(error: &ProbeError) -> Option<&(dyn CallFailure + 'static)> {
        Some(error)
    }
}

impl crate::task::NormalTask for RetryProbe {
    async fn run(self, _context: &TaskCtx) -> Result<(), ProbeError> {
        Err(ProbeError("boom".to_owned()))
    }
}
