use super::*;
use crate::runtime::{admit_encoded_root, EncodedRoot};
use crate::{
    InstalledTaskAdapter, InstanceTrigger, LocalCronPlacement, RetryPolicy, TaskOptions,
    TaskOrigin, TaskSettings, TaskSpec as _,
};
use bytes::Bytes;
use std::any::TypeId;
use std::sync::atomic::Ordering;

/// 停机与 worker 结算竞争：持久 retry 已写入存储时，本地必须以交还租约收尾，不能落终态 Failed。
#[tokio::test]
async fn a_persisted_retry_is_not_settled_as_failed_by_a_concurrent_shutdown() {
    let registry = crate::registry::Registry::default();
    registry.register_normal::<RetryProbe>().unwrap();
    let runner = registry.runner::<RetryProbe>().unwrap();
    let shared = RuntimeShared::new(
        Arc::new(TaskSettings::default()),
        InstalledTaskAdapter::local().inner(),
        Arc::new(LocalCronPlacement),
        Default::default(),
    );
    let retry = RetryPolicy::fixed(3, Duration::from_millis(10)).unwrap();
    let root = EncodedRoot {
        fixed_id: None,
        kind: RetryProbe::KIND,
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
        options: TaskOptions::new(64).unwrap().with_retry(retry),
        durable: None,
        attempt: 0,
        actor: kxed_core::audit::Actor::system(),
    };
    let deadline = Instant::now() + Duration::from_secs(1);
    let entry = admit_encoded_root(&shared, root, deadline)
        .await
        .unwrap()
        .entry;
    let mut work = entry.take_ready_work().unwrap();
    work.retry_due = Some(Instant::now() + Duration::from_millis(10));
    shared.stopping.store(true, Ordering::Release);

    let error = Bytes::from_static(b"\"boom\"");
    let result = WorkerResult::Execution(Execution::Business(error));
    finish_worker(
        &shared,
        WorkerDone {
            entry: entry.clone(),
            work,
            result,
        },
    );

    assert_eq!(entry.status(), TaskStatus::Cancelled);
    shared.expire_all();
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct RetryProbe;

impl crate::TaskSpec for RetryProbe {
    type Output = ();
    type Error = String;
    const KIND: u16 = 45_102;
    const IDENTITY: &'static str = "test.worker-retry-probe";
    const VERSION: u32 = 1;
    const MODE: crate::TaskMode = crate::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}

impl crate::NormalTask for RetryProbe {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async { Err("boom".to_owned()) })
    }
}
