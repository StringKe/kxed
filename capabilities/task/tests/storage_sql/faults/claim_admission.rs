use super::super::service_support::{options, settings, settled, until, Probe, ProbeState};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use bytes::Bytes;
use kxed_core::testing::PluginHarness;
use kxed_task::storage::{TaskStore, TaskStoreError};
use kxed_task::{
    IdempotencyKey, InstanceTrigger, LocalTaskControlAdapter, RemoteExecuteRequest,
    TaskControlAdapter, TaskControlFanout, TaskControlFuture, TaskControlOp, TaskId, TaskOrigin,
    TaskOutcome, TaskOwnerTag, TaskPlugin, TaskService, TaskSpec, TaskSubmitError,
};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 只记录带完成 TaskId 的提示；接纳提示另走 `notify_admission`，不计入。
#[derive(Default)]
pub(super) struct SettledHints(pub(super) Mutex<Vec<Bytes>>);

impl TaskControlAdapter for SettledHints {
    fn notify_storage(&self, wire: Bytes) {
        self.0.lock().unwrap().push(wire);
    }

    fn notify_admission(&self, _wire: Bytes) {}

    fn broadcast(&self, op: TaskControlOp, wire: Bytes, deadline: Duration) -> TaskControlFanout {
        LocalTaskControlAdapter.broadcast(op, wire, deadline)
    }

    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOp,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture {
        LocalTaskControlAdapter.send_to(target, op, wire, deadline)
    }
}

fn blocking_remote_request() -> Bytes {
    let probe = Probe {
        wait: true,
        failures: 0,
    };
    Bytes::from(
        postcard::to_allocvec(&RemoteExecuteRequest {
            kind: Probe::KIND,
            identity: Probe::IDENTITY.to_owned(),
            version: Probe::VERSION,
            task_id: TaskId::from_bytes([7; 16]),
            attempt: 0,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            context_deadline_unix_millis: None,
            idempotency_key: None,
            result_limit: 128,
            payload: Bytes::from(postcard::to_allocvec(&probe).unwrap()),
            affinity: None,
            actor: None,
            attempt_deadline_unix_millis: None,
        })
        .unwrap(),
    )
}

/// 领取后本机准入失败：记录交还但任务没有结束，不发完成提示，这条 lane 按存储退避而不是立即重领。
#[tokio::test]
async fn a_claim_rejected_by_local_admission_backs_off_without_a_settled_hint() {
    rejected_claims_back_off(false).await;
}

/// 退避期间持续提交，每次接纳提示都唤醒 dispatcher，领取轮数仍受退避约束。
#[tokio::test]
async fn admission_hints_during_a_rejection_backoff_keep_the_backoff() {
    rejected_claims_back_off(true).await;
}

/// 已领取的记录还在等本机容量时 drain 关闭了准入：记录照常交还，不计入准入拒绝。
#[tokio::test]
async fn a_claim_closed_by_the_drain_while_awaiting_admission_is_not_a_rejection() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.running_concurrency = 1;
    config.graph_per_root_in_flight = 1;
    config.ready_items = 1;
    // 结果保留区留出余量：满了会立即拒绝，等待只发生在 ready 队列上。
    config.result_items = 2;
    config.admission_deadline = Duration::from_secs(5);
    config.storage_lease_duration = Duration::from_secs(30);
    config.remote_execute_deadline = Duration::from_secs(30);
    let mut harness = PluginHarness::new()
        .state(ProbeState::new(1))
        .plugin(TaskPlugin::new(config).with_storage(store.clone()))
        .boot()
        .await
        .unwrap();
    let service = harness.require_state::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    let state = harness.require_state::<ProbeState>().unwrap();
    let executor = service.clone();
    let remote = tokio::spawn(async move {
        executor
            .accept_remote_execution(blocking_remote_request())
            .await
    });
    until(|| !state.attempts.lock().unwrap().is_empty()).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let task = service
        .submit(probe, InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| store.claimed.load(Ordering::Acquire) >= 1).await;
    service.close_external();
    state.gate.add_permits(1);
    remote.await.unwrap().unwrap();
    harness.shutdown().await.unwrap();
    let metrics = service.render_metrics();
    for reason in ["closed", "timeout"] {
        let line = format!("kxed_task_reject_total{{scope=\"admission\",reason=\"{reason}\"}} 0");
        assert!(metrics.lines().any(|metric| metric == line), "{metrics}");
    }
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert!(record.lease.is_none());
    assert_eq!(record.status, kxed_task::TaskStatus::Queued);
    assert_eq!(*state.attempts.lock().unwrap(), vec![0]);
}

/// 100ms 准入时限同样约束提交写入，MySQL 忙时提交得到合同内的 CommitUnknown；同一幂等键重提交收敛到同一条记录。
async fn submit_idempotently(service: &TaskService) -> kxed_task::TaskHandle<Probe> {
    let options = options().with_idempotency_key(IdempotencyKey::new("rejected-claim").unwrap());
    let submit = async {
        loop {
            let probe = Probe {
                wait: false,
                failures: 0,
            };
            match service
                .submit(probe, InstanceTrigger::Now, options.clone())
                .await
            {
                Ok(task) => return task,
                Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(_))) => {}
                Err(error) => panic!("{error:?}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), submit)
        .await
        .unwrap()
}

async fn rejected_claims_back_off(keep_submitting: bool) {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let hints = Arc::new(SettledHints::default());
    let mut config = settings();
    config.running_concurrency = 1;
    config.ready_items = 1;
    config.result_items = 2;
    config.graph_per_root_in_flight = 1;
    config.admission_deadline = Duration::from_millis(100);
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Duration::from_millis(500);
    config.remote_execute_deadline = Duration::from_secs(30);
    let plugin = TaskPlugin::new(config)
        .with_storage(store.clone())
        .with_control_adapter(hints.clone());
    let mut harness = PluginHarness::new()
        .state(ProbeState::new(1))
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let service = harness.require_state::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    let state = harness.require_state::<ProbeState>().unwrap();
    let executor = service.clone();
    let remote = tokio::spawn(async move {
        executor
            .accept_remote_execution(blocking_remote_request())
            .await
    });
    until(|| !state.attempts.lock().unwrap().is_empty()).await;
    let task = submit_idempotently(&service).await;
    until(|| store.claimed.load(Ordering::Acquire) >= 1).await;
    let first = store.claimed.load(Ordering::Acquire);
    let window = tokio::time::Instant::now() + Duration::from_millis(1500);
    while keep_submitting && tokio::time::Instant::now() < window {
        let probe = Probe {
            wait: false,
            failures: 0,
        };
        // 提交写入同样受 100ms 准入时限约束，数据库忙时得到 CommitUnknown 属合同内结果；这里只需要接纳提示。
        match service.submit(probe, InstanceTrigger::Now, options()).await {
            Ok(_) | Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(_))) => {}
            Err(error) => panic!("{error:?}"),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep_until(window).await;
    let rounds = store.claimed.load(Ordering::Acquire) - first;
    // 存储退避 400ms（poll 500ms 与 control 400ms 取小）加准入时限 100ms：1.5s 内约 3 轮；立即重领时每轮只隔准入时限，约 15 轮。
    // 每 50ms 一次的接纳提示若清掉退避，被拒后下一次提示即重领，约 10 轮。
    assert!((1..=5).contains(&rounds), "claim rounds in 1.5s: {rounds}");
    assert!(hints.0.lock().unwrap().is_empty());
    assert_eq!(*state.attempts.lock().unwrap(), vec![0]);
    state.gate.add_permits(1);
    remote.await.unwrap().unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    harness.shutdown().await.unwrap();
}
