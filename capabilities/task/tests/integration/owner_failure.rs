use crate::support;

use kxed_task::{
    CancelOutcome, CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement, CronSchedule,
    InstanceTrigger, NormalTask, ResultReadError, TaskContext, TaskControlError, TaskFuture,
    TaskHandle, TaskMode, TaskOutcome, TaskService, TaskSettings, TaskSpec, TaskStatus,
    TaskSubmitError,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::metrics::{gauge, wait_for_gauge};
use support::{options, wait_for, EchoTask, GateTask};
use tokio::sync::Notify;

static TRACKED_RUNS: AtomicUsize = AtomicUsize::new(0);
static TRACKED_STARTED: Notify = Notify::const_new();

/// 记录真实执行次数的长驻 Task：owner 故障后结算成 `Lost` 不得重放业务。
#[derive(Serialize, Deserialize)]
struct TrackedTask;

impl TaskSpec for TrackedTask {
    type Output = ();
    type Error = String;
    const KIND: u16 = 46_101;
    const IDENTITY: &'static str = "test.owner-failure-tracked";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 16;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for TrackedTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            TRACKED_RUNS.fetch_add(1, Ordering::AcqRel);
            TRACKED_STARTED.notify_one();
            std::future::pending::<Result<(), String>>().await
        })
    }
}

struct SchedulerFault {
    fired: Notify,
}

impl CronPlacement for SchedulerFault {
    fn ownership(&self, _: &[u8; 16]) -> CronOwnership {
        // 故意违反 SPI 的无 panic 要求，检查 owner 已经故障后的框架行为。
        self.fired.notify_one();
        panic!("injected scheduler fault");
    }

    fn send_seen_handoff(&self, _: &[u8; 16], _: bytes::Bytes, _: Duration) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}

fn faulty_service(settings: TaskSettings) -> (TaskService, Arc<SchedulerFault>) {
    let fault = Arc::new(SchedulerFault {
        fired: Notify::new(),
    });
    let service = TaskService::with_adapter_and_placement(
        settings,
        kxed_task::InstalledTaskAdapter::local().inner(),
        fault.clone(),
    )
    .unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    (service, fault)
}

/// 注册一条每秒到期的 schedule，让 scheduler 在下一轮扫描里撞上 panic。通知发生在 panic
/// 之前，只有 current_thread 用例能据此推断退出 guard 已跑完；multi_thread 用例必须再等一个可观测结果。
async fn arm_fault(service: &TaskService, fault: &SchedulerFault) {
    service
        .schedule_cron(
            EchoTask(vec![2]),
            CronSchedule::parse("* * * * * * *").unwrap(),
            options(128),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), fault.fired.notified())
        .await
        .unwrap();
}

async fn running_gate(service: &TaskService, id: u64) -> TaskHandle<GateTask> {
    let running = service
        .submit(
            GateTask {
                id,
                padding: vec![1],
                cooperative: false,
            },
            InstanceTrigger::Now,
            options(128),
        )
        .await
        .unwrap();
    wait_for(&running, TaskStatus::Running).await;
    running
}

async fn failed_service(id: u64) -> (TaskService, TaskHandle<GateTask>) {
    let (service, fault) = faulty_service(TaskSettings::default());
    let running = running_gate(&service, id).await;
    arm_fault(&service, &fault).await;
    (service, running)
}

#[tokio::test]
async fn a_dead_scheduler_cannot_accept_another_root() {
    let (service, _running) = failed_service(99_010).await;
    let accepted = service
        .submit(EchoTask(vec![3]), InstanceTrigger::Now, options(128))
        .await;
    let closed = matches!(accepted, Err(TaskSubmitError::Closed));
    let observed = accepted.as_ref().ok().map(|handle| handle.id());
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert!(
        closed,
        "dead scheduler accepted another root {observed:?}; cleanup={cleanup:?}"
    );
}

#[tokio::test]
async fn a_root_whose_scheduler_failed_does_not_wait_forever_for_its_result() {
    let (service, running) = failed_service(99_011).await;
    let settled = tokio::time::timeout(Duration::from_secs(3), running.result()).await;
    let status = running.status().await;
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    let settled = settled.expect("result stayed pending after the scheduler failed");
    let outcome = settled.expect("a dead owner must publish a terminal outcome");
    assert_eq!(outcome.as_ref(), &TaskOutcome::Lost, "cleanup={cleanup:?}");
    assert_eq!(status, Ok(TaskStatus::Lost));
}

#[tokio::test]
async fn a_dead_scheduler_publishes_lost_without_replaying_business() {
    let (service, fault) = faulty_service(TaskSettings::default());
    service.register_normal::<TrackedTask>().unwrap();
    let running = service
        .submit(TrackedTask, InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), TRACKED_STARTED.notified())
        .await
        .unwrap();
    arm_fault(&service, &fault).await;
    let outcome = tokio::time::timeout(Duration::from_secs(3), running.result())
        .await
        .expect("result stayed pending after the scheduler failed");
    let late = running.cancel().await;
    let runs = TRACKED_RUNS.load(Ordering::Acquire);
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert_eq!(outcome.unwrap().as_ref(), &TaskOutcome::Lost);
    assert_eq!(
        late,
        Ok(CancelOutcome::TooLate {
            status: TaskStatus::Lost
        }),
        "cancel after an owner failure must be a stable verdict; cleanup={cleanup:?}"
    );
    assert_eq!(runs, 1, "a dead owner replayed the business handler");
}

#[tokio::test]
async fn results_published_before_the_fault_survive_and_stay_readable() {
    let (service, fault) = faulty_service(TaskSettings::default());
    let done = service
        .submit(EchoTask(vec![7]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    let before = done.result().await;
    let running = running_gate(&service, 99_015).await;
    arm_fault(&service, &fault).await;
    let lost = tokio::time::timeout(Duration::from_secs(3), running.result())
        .await
        .expect("result stayed pending after the scheduler failed");
    let after = done.result().await;
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert_eq!(before.unwrap().as_ref(), &TaskOutcome::Succeeded(vec![7]));
    assert_eq!(
        after.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![7]),
        "an owner failure discarded results published before it; cleanup={cleanup:?}"
    );
    assert_eq!(lost.unwrap().as_ref(), &TaskOutcome::Lost);
}

/// janitor 靠 `Notify` 唤醒；多线程 runtime 下 `notify_waiters` 与首次 poll
/// 真正并发，单线程 runtime 掩盖不了漏掉的入队。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dead_scheduler_still_expires_results_and_returns_quota() {
    let mut settings = TaskSettings::default();
    settings.result_ttl = Duration::from_secs(2);
    let (service, fault) = faulty_service(settings);
    let running = running_gate(&service, 99_016).await;
    arm_fault(&service, &fault).await;
    let lost = tokio::time::timeout(Duration::from_secs(3), running.result())
        .await
        .expect("result stayed pending after the scheduler failed");
    let published = gauge(&service.render_metrics(), "kxed_task_results_items");
    let reclaimed = wait_for_gauge(&service, "kxed_task_results_items", 0).await
        && wait_for_gauge(&service, "kxed_task_results_bytes", 0).await;
    let snapshot = service.render_metrics();
    let expired = running.result().await;
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert_eq!(lost.unwrap().as_ref(), &TaskOutcome::Lost);
    assert!(
        published.is_some_and(|items| items > 0),
        "the Lost outcome was never published; published={published:?}, cleanup={cleanup:?}"
    );
    assert!(reclaimed, "a dead owner leaked result quota: {snapshot}");
    assert_eq!(expired, Err(ResultReadError::ResultExpired));
}

#[tokio::test]
async fn shutdown_reports_a_dead_scheduler_as_owner_unavailable() {
    let (service, _running) = failed_service(99_012).await;
    let result = service.shutdown_for(Duration::from_millis(100)).await;
    assert_eq!(result, Err(TaskControlError::OwnerUnavailable));
}

#[test]
fn dropping_a_runtime_before_the_scheduler_is_polled_closes_the_service() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = runtime.block_on(async { TaskService::new(TaskSettings::default()).unwrap() });
    drop(runtime);
    let observer = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    observer.block_on(async {
        service.register_normal::<EchoTask>().unwrap();
        let result = service
            .submit(EchoTask(vec![1]), InstanceTrigger::Now, options(128))
            .await;
        assert!(matches!(result, Err(TaskSubmitError::Closed)));
        assert_eq!(
            service.shutdown_for(Duration::from_secs(1)).await,
            Err(TaskControlError::OwnerUnavailable)
        );
    });
}

#[tokio::test]
async fn a_dead_scheduler_closes_remote_execution_admission() {
    let (service, _running) = failed_service(99_013).await;
    let request = kxed_task::RemoteExecuteRequest {
        kind: <EchoTask as kxed_task::TaskSpec>::KIND,
        identity: <EchoTask as kxed_task::TaskSpec>::IDENTITY.to_owned(),
        version: <EchoTask as kxed_task::TaskSpec>::VERSION,
        task_id: kxed_task::TaskId::from_bytes([4; 16]),
        attempt: 0,
        origin: kxed_task::TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: None,
        idempotency_key: None,
        result_limit: 128,
        payload: postcard::to_allocvec(&EchoTask(vec![4])).unwrap().into(),
        affinity: None,
        actor: None,
        attempt_deadline_unix_millis: None,
    };
    let wire = service
        .accept_remote_execution(postcard::to_allocvec(&request).unwrap().into())
        .await
        .unwrap();
    let result: kxed_task::RemoteExecuteReply = postcard::from_bytes(&wire).unwrap();
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert!(
        matches!(
            result,
            kxed_task::RemoteExecuteReply::Rejected(kxed_task::RemoteRejection::Closed)
        ),
        "dead owner executed a remote Task: {result:?}; cleanup={cleanup:?}"
    );
}

/// ready pool 打满时，due 的定时项停在 promotion 里等 byte permit。那一刻它
/// 已经离开 scheduled 队列，只被 engine 的局部 future 持有，退出 guard 必须
/// 仍能扫到它。
#[tokio::test]
async fn a_task_stuck_in_promotion_is_settled_when_the_owner_fails() {
    let blocker = GateTask {
        id: 99_017,
        padding: vec![7; 32],
        cooperative: false,
    };
    let stalled = GateTask {
        id: 99_018,
        padding: vec![9; 32],
        cooperative: false,
    };
    let payload = postcard::to_allocvec(&blocker).unwrap().len();
    assert_eq!(payload, postcard::to_allocvec(&stalled).unwrap().len());
    let mut settings = TaskSettings::default();
    settings.ready_bytes = payload;
    let (service, fault) = faulty_service(settings);
    let running = service
        .submit(blocker, InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let stuck = service
        .submit(
            stalled,
            InstanceTrigger::after(Duration::from_millis(20)).unwrap(),
            options(128),
        )
        .await
        .unwrap();
    // 两份 ready item 但只有一份 byte 额度：promotion 已经拿到 item，还在等 bytes。
    let entered = wait_for_gauge(&service, "kxed_task_ready_items", 2).await;
    let phase = stuck.status().await;
    arm_fault(&service, &fault).await;
    let outcome = tokio::time::timeout(Duration::from_secs(3), stuck.result())
        .await
        .expect("a Task stuck in promotion never settled after the owner failed");
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert!(entered, "the Task never reached the promotion window");
    assert_eq!(
        phase,
        Ok(TaskStatus::Scheduled),
        "the Task left the promotion window before the fault"
    );
    assert_eq!(
        outcome.unwrap().as_ref(),
        &TaskOutcome::Lost,
        "cleanup={cleanup:?}"
    );
}
