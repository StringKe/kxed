use crate::support;

use kxed_runtime::task::{
    CancelOutcome, CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement, CronSchedule,
    InstanceTrigger, NormalTask, ResultReadError, TaskControlError, TaskCtx, TaskHandle, TaskMode,
    TaskOutcome, TaskService, TaskSettings, TaskSpec, TaskStatus, TaskSubmitError,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::metrics::{gauge, wait_for_gauge};
use support::{wait_for, EchoTask, GateTask};
use tokio::sync::Notify;

static TRACKED_RUNS: AtomicUsize = AtomicUsize::new(0);
static TRACKED_STARTED: Notify = Notify::const_new();

/// 记录真实执行次数的长驻 Task：owner 故障后结算成 `Lost` 不得重放业务。
#[derive(Serialize, Deserialize)]
struct TrackedTask;

impl TaskSpec for TrackedTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 46_101;
    const NAME: &'static str = "test.owner-failure-tracked";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 16;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for TrackedTask {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        TRACKED_RUNS.fetch_add(1, Ordering::AcqRel);
        TRACKED_STARTED.notify_one();
        std::future::pending::<Result<(), String>>().await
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
        kxed_runtime::task::InstalledTaskAdapter::local().inner(),
        fault.clone(),
    )
    .unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    (service, fault)
}

/// 注册每秒到期的计划，使调度器在下一轮扫描中触发注入的 panic。
/// 通知发在 panic 前，多线程运行时用例需继续等待可观测终态以确认退出守卫执行完毕。
async fn arm_fault(service: &TaskService, fault: &SchedulerFault) {
    service
        .schedule_cron(
            CronSchedule::parse("* * * * * * *").unwrap(),
            EchoTask(vec![2]),
        )
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, fault.fired.notified())
        .await
        .unwrap();
}

async fn running_gate(service: &TaskService, id: u64) -> TaskHandle<GateTask> {
    let running = service
        .submit(GateTask {
            id,
            padding: vec![1],
            cooperative: false,
        })
        .max_result(128)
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
    let accepted = service.submit(EchoTask(vec![3])).max_result(128).await;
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
    let settled = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.outcome()).await;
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
    let running = service.submit(TrackedTask).max_result(128).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, TRACKED_STARTED.notified())
        .await
        .unwrap();
    arm_fault(&service, &fault).await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.outcome())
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
        .submit(EchoTask(vec![7]))
        .max_result(128)
        .await
        .unwrap();
    let before = done.outcome().await;
    let running = running_gate(&service, 99_015).await;
    arm_fault(&service, &fault).await;
    let lost = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.outcome())
        .await
        .expect("result stayed pending after the scheduler failed");
    let after = done.outcome().await;
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert_eq!(before.unwrap().as_ref(), &TaskOutcome::Succeeded(vec![7]));
    assert_eq!(
        after.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![7]),
        "an owner failure discarded results published before it; cleanup={cleanup:?}"
    );
    assert_eq!(lost.unwrap().as_ref(), &TaskOutcome::Lost);
}

/// 清理协程依赖 `Notify` 唤醒，在多线程运行时下并发验证通知与首次轮询无漏唤醒。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dead_scheduler_still_expires_results_and_returns_quota() {
    let mut settings = TaskSettings::default();
    settings.result_ttl = Duration::from_secs(2);
    let (service, fault) = faulty_service(settings);
    let running = running_gate(&service, 99_016).await;
    arm_fault(&service, &fault).await;
    let lost = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.outcome())
        .await
        .expect("result stayed pending after the scheduler failed");
    let published = gauge(&service.render_metrics(), "kxed_task_results_items");
    let reclaimed = wait_for_gauge(&service, "kxed_task_results_items", 0).await
        && wait_for_gauge(&service, "kxed_task_results_bytes", 0).await;
    let snapshot = service.render_metrics();
    let expired = running.outcome().await;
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
        let result = service.submit(EchoTask(vec![1])).max_result(128).await;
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
    let request = kxed_runtime::task::RemoteExecuteRequest {
        kind: <EchoTask as kxed_runtime::task::TaskSpec>::KEY,
        name: <EchoTask as kxed_runtime::task::TaskSpec>::NAME.to_owned(),
        version: <EchoTask as kxed_runtime::task::TaskSpec>::VERSION,
        task_id: kxed_runtime::task::TaskId::from_bytes([4; 16]),
        attempt: 0,
        origin: kxed_runtime::task::TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_ms: None,
        idempotency_key: None,
        result_limit: 128,
        payload: crate::support::payload(&EchoTask(vec![4])),
        affinity: None,
        actor: None,
        attempt_deadline_unix_ms: None,
        trace: None,
        progress: None,
        request_id: None,
    };
    let wire = service
        .accept_remote_execution(postcard::to_allocvec(&request).unwrap().into())
        .await
        .unwrap();
    let result: kxed_runtime::task::RemoteExecuteReply = postcard::from_bytes(&wire).unwrap();
    let cleanup = service.shutdown_for(Duration::from_millis(100)).await;
    assert!(
        matches!(
            result,
            kxed_runtime::task::RemoteExecuteReply::Rejected(
                kxed_runtime::task::RemoteRejection::Closed
            )
        ),
        "dead owner executed a remote Task: {result:?}; cleanup={cleanup:?}"
    );
}

/// 就绪池字节配额占满时，到期的定时任务离开 scheduled 队列并停在晋升阶段等待字节许可。
/// 此时任务仅由引擎局部 future 持有，调度器故障退出时仍将其结算为 `Lost`。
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
    let payload = crate::support::payload(&blocker).len();
    assert_eq!(payload, crate::support::payload(&stalled).len());
    let mut settings = TaskSettings::default();
    settings.ready_bytes = payload;
    let (service, fault) = faulty_service(settings);
    let running = service.submit(blocker).max_result(128).await.unwrap();
    wait_for(&running, TaskStatus::Running).await;
    let stuck = service
        .submit(stalled)
        .after(Duration::from_millis(20))
        .max_result(128)
        .await
        .unwrap();
    // 两份 ready item 但只有一份 byte 额度：promotion 已经拿到 item，还在等 bytes。
    let entered = wait_for_gauge(&service, "kxed_task_ready_items", 2).await;
    let phase = stuck.status().await;
    arm_fault(&service, &fault).await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, stuck.outcome())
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
