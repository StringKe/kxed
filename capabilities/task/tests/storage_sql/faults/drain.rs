use super::claim_admission::SettledHints;
use super::{until_external_closed, untimed_settings, FaultStore, UNTESTED_DEADLINE};
use crate::graph_service::support::{result, single_slot, Fold, Host};
use crate::service_support::{settings, until, Probe, ProbeState};
use crate::support::DatabaseFixture;
use kxed_core::testing::PluginHarness;
use kxed_task::storage::TaskStore;
use kxed_task::{
    ChildKey, MapCtx, MapReport, MapTask, TaskMode, TaskOutcome, TaskPlugin, TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// 三个 child 都要等 gate，单执行槽下同一时刻只有一个 child 在跑，其余留在存储里等领取。
#[derive(Serialize, Deserialize)]
struct Gated;

impl TaskSpec for Gated {
    type Output = MapReport;
    type Error = String;
    const KEY: u64 = 44_340;
    const NAME: &'static str = "test.stored-gated";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for Gated {
    type Child = Probe;

    async fn map(self, ctx: &MapCtx<Probe>) -> Result<(), String> {
        for child in 0..3 {
            let probe = Probe {
                wait: true,
                failures: 0,
            };
            ctx.emit_child(ChildKey::new(child.to_string()).unwrap(), probe)
                .await
                .map_err(|error| error.to_string())?;
        }
        ctx.seal().await.map_err(|error| error.to_string())
    }
}

async fn host(fixture: &DatabaseFixture, id: u32) -> Host {
    let host = Host::new(Arc::new(fixture.store.clone()), id, single_slot()).await;
    host.service.register_map::<Gated>().unwrap();
    host
}

/// drain 后本机不再领取 child：等待 child 的 root 必须随即交还，drain 只等已在跑的 child，
/// 不能空等到退出窗口超时；交还的 root 没有结束，不发它的完成提示，由下一个进程接着协调到终态。
#[tokio::test]
async fn a_draining_process_hands_back_a_root_that_waits_for_unclaimed_children() {
    let fixture = DatabaseFixture::new().await;
    let hints = Arc::new(SettledHints::default());
    let plugin = TaskPlugin::new(single_slot())
        .with_storage(Arc::new(fixture.store.clone()))
        .with_control_adapter(hints.clone());
    let mut first = PluginHarness::new()
        .state(ProbeState::new(1))
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let service = first.require_state::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    service.register_map::<Gated>().unwrap();
    let first_children = first.require_state::<ProbeState>().unwrap();
    let task = service.submit(Gated).max_result(512).await.unwrap();
    until(|| first_children.attempts.lock().unwrap().len() == 1).await;
    let root = task.id();
    let store = fixture.store.clone();
    let children = first_children.clone();
    // 只有 root 交还之后才放行在跑的 child：修复前 root 一直持有租约，drain 必然等到窗口结束。
    let unblock = tokio::spawn(async move {
        loop {
            let record = store.inspect(root).await.unwrap().found().unwrap();
            if record.lease.is_none() {
                children.gate.add_permits(1);
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    service
        .drain_for(Duration::from_secs(3))
        .await
        .expect("drain 只等在跑的 child，不等 root");
    unblock.await.unwrap();
    let record = fixture.store.inspect(root).await.unwrap().found().unwrap();
    assert!(!record.status.is_terminal(), "{:?}", record.status);
    first.shutdown().await.unwrap();
    let root_hinted = hints
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|wire| wire.windows(16).any(|window| window == root.as_bytes()));
    assert!(
        !root_hinted,
        "a handed-back root must not send a settled hint"
    );
    let second = host(&fixture, 2).await;
    second.children.gate.add_permits(2);
    let outcome = result(&task).await;
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!((report.accepted, report.succeeded), (3, 3));
    assert_eq!(*first_children.attempts.lock().unwrap(), vec![0]);
    assert_eq!(second.children.attempts.lock().unwrap().len(), 2);
    second.service.shutdown().await.unwrap();
}

/// 下一次 attempt 晚于 drain 窗口的重试等待随 drain 开始交还：drain 不等到超时，记录保留重试检查点。
#[tokio::test]
async fn a_retry_due_after_the_drain_window_is_released_when_the_drain_starts() {
    use crate::support::{retry_checkpoint, retrying};
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    let host =
        crate::service_support::Host::with_settings(Arc::new(fixture.store.clone()), 1, config)
            .await;
    let failing = Probe {
        wait: false,
        failures: 1,
    };
    let submit = host.service.submit(failing);
    let task = retrying(submit, "drain-releases-retry", Duration::from_secs(30))
        .await
        .unwrap();
    retry_checkpoint(&fixture.store, task.id()).await;
    host.service
        .drain_for(Duration::from_secs(1))
        .await
        .expect("the retry cannot run inside the window and must not hold the drain");
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(record.status, kxed_task::TaskStatus::Scheduled);
    assert!(record.lease.is_none());
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
}

/// drain 开始时仍在途的领取带回图 root：交还而不在 drain 中启动 mapper，由下一个进程运行。
#[tokio::test]
async fn a_graph_root_claimed_across_the_drain_start_is_handed_back() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.hold_claim_reply.store(true, Ordering::Release);
    let first = Host::new(store.clone(), 1, untimed_settings()).await;
    let task = first
        .service
        .submit(Fold::new(1))
        .max_result(512)
        .await
        .unwrap();
    until(|| store.claimed.load(Ordering::Acquire) >= 1).await;
    let draining = {
        let service = first.service.clone();
        tokio::spawn(async move { service.drain_for(UNTESTED_DEADLINE).await })
    };
    until_external_closed(&first.service).await;
    store.hold_claim_reply.store(false, Ordering::Release);
    draining.await.unwrap().unwrap();
    assert_eq!(first.stages.maps.load(Ordering::Acquire), 0);
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert!(
        record.lease.is_none(),
        "drain returned before the claimed root was handed back"
    );
    first.service.shutdown().await.unwrap();
    assert!(!record.status.is_terminal(), "{:?}", record.status);
    let second = Host::new(Arc::new(fixture.store.clone()), 2, settings()).await;
    let outcome = result(&task).await;
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
        "{outcome:?}"
    );
    assert_eq!(second.stages.maps.load(Ordering::Acquire), 1);
    second.service.shutdown().await.unwrap();
}
