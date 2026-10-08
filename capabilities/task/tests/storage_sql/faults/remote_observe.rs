use super::super::service_support::{options, settings, settled, until, Probe, ProbeState};
use super::{DatabaseFixture, FaultStore};
use bytes::Bytes;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_task::storage::TaskStore;
use kxed_task::{
    InstanceTrigger, RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskFailure,
    TaskOutcome, TaskPlugin, TaskRoute, TaskRouteAdapter, TaskService,
};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

struct Forward(OnceLock<Arc<TaskService>>);

impl TaskRouteAdapter for Forward {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Affine
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let destination = self.0.get().cloned();
        Box::pin(async move {
            let destination = destination.ok_or(RemoteExecuteError::NotAttempted)?;
            destination
                .accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

struct ReceiverOnly;

impl TaskRouteAdapter for ReceiverOnly {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Local
    }

    fn local_execution_allowed(&self) -> bool {
        false
    }

    fn execute_remote(
        &self,
        _: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }
}

async fn host(
    store: Arc<dyn TaskStore>,
    id: u32,
    adapter: Arc<dyn TaskRouteAdapter>,
) -> RunningPluginHarness {
    let harness = PluginHarness::new()
        .state(ProbeState::new(id))
        .plugin(
            TaskPlugin::new(settings())
                .with_adapter(adapter)
                .with_storage(store),
        )
        .boot()
        .await
        .unwrap();
    harness
        .require_state::<TaskService>()
        .unwrap()
        .register_normal::<Probe>()
        .unwrap();
    harness
}

/// 接收端首次核对租约时存储暂不可用，handler 一次都没有运行：记录交还后重新投递，
/// 不能按 attempt 超时结算成终态失败。
#[tokio::test]
async fn a_receiver_that_cannot_read_the_lease_hands_the_task_back_without_a_terminal_failure() {
    run_with_failed_observations(false).await;
}

/// 执行中一次读租约失败不代表租约已失：沿用上次确认的期限继续跑，handler 正常完成。
#[tokio::test]
async fn a_transient_lease_read_during_execution_does_not_abort_the_handler() {
    run_with_failed_observations(true).await;
}

async fn run_with_failed_observations(during_execution: bool) {
    let fixture = DatabaseFixture::new().await;
    let faulty = FaultStore::new(fixture.store.clone());
    if !during_execution {
        faulty.fail_observations.store(1, Ordering::Release);
    }
    let mut destination = host(faulty.clone(), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let forward = Arc::new(Forward(OnceLock::new()));
    forward
        .0
        .set(destination.require_state::<TaskService>().unwrap())
        .ok();
    let mut source = host(Arc::new(fixture.store.clone()), 1, forward).await;
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(
            Probe {
                wait: during_execution,
                failures: 0,
            },
            InstanceTrigger::Now,
            options().with_affinity(TaskAffinity::new("room", &b"one"[..]).unwrap()),
        )
        .await
        .unwrap();
    if during_execution {
        until(|| state.attempts.lock().unwrap().len() == 1).await;
        faulty.fail_observations.store(1, Ordering::Release);
        until(|| faulty.fail_observations.load(Ordering::Acquire) == 0).await;
        state.gate.add_permits(1);
    }
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    assert_eq!(faulty.fail_observations.load(Ordering::Acquire), 0);
    assert_eq!(*state.attempts.lock().unwrap(), vec![0]);
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

/// 协调端每 1/3 租期续租一次，接收端按同一节奏观察租约，不按存储轮询间隔与本机续租争用连接池。
#[tokio::test]
async fn a_running_remote_handler_observes_its_lease_at_the_renewal_cadence() {
    let fixture = DatabaseFixture::new().await;
    let faulty = FaultStore::new(fixture.store.clone());
    let mut destination = host(faulty.clone(), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let forward = Arc::new(Forward(OnceLock::new()));
    forward
        .0
        .set(destination.require_state::<TaskService>().unwrap())
        .ok();
    let mut source = host(Arc::new(fixture.store.clone()), 1, forward).await;
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options().with_affinity(TaskAffinity::new("room", &b"one"[..]).unwrap()),
        )
        .await
        .unwrap();
    until(|| state.attempts.lock().unwrap().len() == 1).await;
    let before = faulty.observations.load(Ordering::Acquire);
    tokio::time::sleep(settings().storage_lease_duration).await;
    let observed = faulty.observations.load(Ordering::Acquire) - before;
    state.gate.add_permits(1);
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    // 一个租期内按 1/3 租期（剩余不足时按剩余的 1/3）观察，至多约 5 次；按 20ms 轮询会有数十次。
    assert!(
        (2..=6).contains(&observed),
        "{observed} observations in one lease"
    );
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

/// 接收端始终读不到租约：同一 attempt 至多交还 8 次，之后按结果未知交给 `RetryPolicy`，不会无限改投同一个接收端。
/// 接收端的 `Interrupted` 应答不区分 handler 是否开始过，所以交还用尽后不能断言它没运行。
#[tokio::test]
async fn a_receiver_that_never_reads_the_lease_exhausts_the_handoff_budget() {
    let (outcome, handler_runs, metrics) = run_against_unreadable_lease(false).await;
    assert_eq!(
        outcome,
        TaskOutcome::Failed(TaskFailure::Indeterminate { attempt: 0 })
    );
    assert_eq!(handler_runs, 0);
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"released\"} 8\n"),
        "{metrics}"
    );
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"exhausted\"} 1\n"),
        "{metrics}"
    );
}

/// 损坏的记录重读也不会恢复：接收端当作租约已失，不交还同一 attempt，直接计入这次 attempt。
#[tokio::test]
async fn a_corrupt_lease_record_counts_the_attempt_instead_of_handing_it_back() {
    let (outcome, handler_runs, metrics) = run_against_unreadable_lease(true).await;
    assert_eq!(
        outcome,
        TaskOutcome::Failed(TaskFailure::Indeterminate { attempt: 0 })
    );
    assert_eq!(handler_runs, 0);
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"released\"} 0\n"),
        "{metrics}"
    );
    assert!(
        metrics.contains("kxed_task_handoff_total{outcome=\"exhausted\"} 0\n"),
        "{metrics}"
    );
}

async fn run_against_unreadable_lease(
    corrupt: bool,
) -> (TaskOutcome<(u32, u32), String>, usize, String) {
    let fixture = DatabaseFixture::new().await;
    let faulty = FaultStore::new(fixture.store.clone());
    if corrupt {
        faulty.corrupt_observations.store(true, Ordering::Release);
    } else {
        faulty
            .fail_observations
            .store(usize::MAX, Ordering::Release);
    }
    let mut destination = host(faulty.clone(), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let forward = Arc::new(Forward(OnceLock::new()));
    forward
        .0
        .set(destination.require_state::<TaskService>().unwrap())
        .ok();
    let mut source = host(Arc::new(fixture.store.clone()), 1, forward).await;
    let service = source.require_state::<TaskService>().unwrap();
    let task = service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options().with_affinity(TaskAffinity::new("room", &b"one"[..]).unwrap()),
        )
        .await
        .unwrap();
    // 8 次交还按 20ms 倍增共延后约 5.1s。
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    let handler_runs = state.attempts.lock().unwrap().len();
    let metrics = service.render_metrics();
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
    (outcome.as_ref().clone(), handler_runs, metrics)
}
