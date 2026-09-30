use super::super::service_support::{options, settings, settled, until, Probe, ProbeState};
use super::{DatabaseFixture, FaultStore};
use bytes::Bytes;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_task::storage::TaskStore;
use kxed_task::{
    InstanceTrigger, RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskOutcome,
    TaskPlugin, TaskRoute, TaskRouteAdapter, TaskService,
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
    let outcome = tokio::time::timeout(Duration::from_secs(10), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    assert_eq!(faulty.fail_observations.load(Ordering::Acquire), 0);
    assert_eq!(*state.attempts.lock().unwrap(), vec![0]);
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}
