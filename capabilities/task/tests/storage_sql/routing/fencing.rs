use super::*;
use kxed_task::{CancelOutcome, TaskFailure};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn a_request_from_the_previous_attempt_cannot_execute_under_the_same_owner_lease() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(Some(&fixture), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let remote = destination.require_state::<TaskService>().unwrap();
    let forward = Arc::new(Forward {
        destination: remote.clone(),
        wire: Mutex::new(None),
    });
    let mut source = host(Some(&fixture), 1, forward.clone()).await;
    let retry = kxed_task::RetryPolicy::fixed(2, Duration::from_millis(30))
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(
            Probe {
                wait: true,
                failures: 1,
            },
            InstanceTrigger::Now,
            affine_options()
                .with_retry(retry)
                .with_idempotency_key(kxed_task::IdempotencyKey::new("remote-retry").unwrap()),
        )
        .await
        .unwrap();
    until(|| state.attempts.lock().unwrap().len() == 2).await;
    let old = forward.wire.lock().unwrap().clone().unwrap();
    let reply = remote.accept_remote_execution(old).await.unwrap();
    assert!(matches!(
        kxed_task::decode_remote_reply(&reply),
        Some(kxed_task::RemoteExecuteReply::Aborted)
    ));
    assert_eq!(*state.attempts.lock().unwrap(), vec![0, 1]);
    state.gate.add_permits(1);
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((2, 1))
    );
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

#[tokio::test]
async fn affine_execution_without_the_shared_lease_never_runs_a_handler() {
    let fixture = DatabaseFixture::new().await;
    let other = DatabaseFixture::new().await;
    for storage in [None, Some(&other)] {
        let mut destination = host(storage, 2, Arc::new(ReceiverOnly)).await;
        let remote = destination.require_state::<TaskService>().unwrap();
        let forward = Arc::new(Forward {
            destination: remote,
            wire: Mutex::new(None),
        });
        let mut source = host(Some(&fixture), 1, forward).await;
        let task = source
            .require_state::<TaskService>()
            .unwrap()
            .submit(
                Probe {
                    wait: false,
                    failures: 0,
                },
                InstanceTrigger::Now,
                affine_options(),
            )
            .await
            .unwrap();
        // 没有存储的目标按声明不符拒绝，确定没运行；另一份存储上的目标验租约失败后中止，结果按未知收尾。
        let expected = match storage {
            None => TaskFailure::NotExecuted { attempt: 0 },
            Some(_) => TaskFailure::Indeterminate { attempt: 0 },
        };
        assert_eq!(
            tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &TaskOutcome::Failed(expected)
        );
        assert!(source
            .require_state::<ProbeState>()
            .unwrap()
            .attempts
            .lock()
            .unwrap()
            .is_empty());
        assert!(destination
            .require_state::<ProbeState>()
            .unwrap()
            .attempts
            .lock()
            .unwrap()
            .is_empty());
        source.shutdown().await.unwrap();
        destination.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn persisted_cancellation_drops_the_remote_handler_even_when_it_ignores_its_token() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(Some(&fixture), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let forward = Arc::new(Forward {
        destination: destination.require_state::<TaskService>().unwrap(),
        wire: Mutex::new(None),
    });
    let mut source = host(Some(&fixture), 1, forward).await;
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            affine_options(),
        )
        .await
        .unwrap();
    until(|| state.attempts.lock().unwrap().len() == 1).await;
    assert_eq!(task.cancel().await.unwrap(), CancelOutcome::Cancelled);
    until(|| state.dropped.load(Ordering::Acquire) == 1).await;
    state.gate.add_permits(1);
    assert_eq!(state.finished.load(Ordering::Acquire), 0);
    assert_eq!(
        task.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

#[tokio::test]
async fn remote_observation_does_not_renew_a_retired_coordinator_lease() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(Some(&fixture), 2, Arc::new(ReceiverOnly)).await;
    let state = destination.require_state::<ProbeState>().unwrap();
    let forward = Arc::new(Forward {
        destination: destination.require_state::<TaskService>().unwrap(),
        wire: Mutex::new(None),
    });
    let mut source = host(Some(&fixture), 1, forward).await;
    let task = source
        .require_state::<TaskService>()
        .unwrap()
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            affine_options(),
        )
        .await
        .unwrap();
    until(|| state.attempts.lock().unwrap().len() == 1).await;
    source
        .require_state::<TaskService>()
        .unwrap()
        .shutdown()
        .await
        .unwrap();
    until(|| state.dropped.load(Ordering::Acquire) == 1).await;
    let recovered = crate::service_support::Host::new(Arc::new(fixture.store.clone()), 3).await;
    recovered.state.gate.add_permits(1);
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((3, 0))
    );
    assert_eq!(state.finished.load(Ordering::Acquire), 0);
    recovered.service.shutdown().await.unwrap();
    crate::support::assert_stopped_service_reported(source.shutdown().await);
    destination.shutdown().await.unwrap();
}
