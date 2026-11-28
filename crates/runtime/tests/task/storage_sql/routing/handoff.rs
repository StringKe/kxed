use super::*;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::TaskHandle;
use std::sync::atomic::Ordering;

/// 目标停机不是任务自己的失败：记录不写终态、不计 attempt，协调端停下后由另一个进程以原 attempt 执行。
async fn handed_off(
    fixture: &DatabaseFixture,
    source: &mut RunningPluginHarness,
    task: &TaskHandle<Probe>,
) {
    tokio::time::sleep(Duration::from_millis(200)).await;
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert!(!record.status.is_terminal(), "{:?}", record.status);
    source.shutdown().await.unwrap();
    let recovered = crate::service_support::Host::new(Arc::new(fixture.store.clone()), 3).await;
    recovered.state.gate.add_permits(1);
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((3, 0))
    );
    recovered.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_stopped_affine_target_hands_the_durable_attempt_back_to_storage() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(Some(&fixture), 2, Arc::new(ReceiverOnly)).await;
    let forward = Arc::new(Forward {
        destination: destination.require_state::<TaskService>().unwrap(),
        wire: Mutex::new(None),
    });
    destination.shutdown().await.unwrap();
    let mut source = host(Some(&fixture), 1, forward.clone()).await;
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .affinity(TaskAffinity::new("room", &b"one"[..]).unwrap())
        .await
        .unwrap();
    until(|| forward.wire.lock().unwrap().is_some()).await;
    handed_off(&fixture, &mut source, &task).await;
}

#[tokio::test]
async fn an_affine_handler_interrupted_by_receiver_shutdown_does_not_consume_the_attempt() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(Some(&fixture), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let remote = destination.require_state::<TaskService>().unwrap();
    let forward = Arc::new(Forward {
        destination: remote.clone(),
        wire: Mutex::new(None),
    });
    let mut source = host(Some(&fixture), 1, forward).await;
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .affinity(TaskAffinity::new("room", &b"one"[..]).unwrap())
        .await
        .unwrap();
    until(|| state.attempts.lock().unwrap().len() == 1).await;
    remote.shutdown().await.unwrap();
    until(|| state.dropped.load(Ordering::Acquire) == 1).await;
    handed_off(&fixture, &mut source, &task).await;
    assert_eq!(state.finished.load(Ordering::Acquire), 0);
    crate::support::assert_stopped_service_reported(destination.shutdown().await);
}
