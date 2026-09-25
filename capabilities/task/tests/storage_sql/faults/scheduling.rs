use super::{
    options, until, DatabaseFixture, FaultStore, Host, InstanceTrigger, Probe, TaskOutcome,
};
use crate::service_support::{settings, settled};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[tokio::test]
async fn partial_claims_fill_idle_execution_slots_before_the_next_storage_poll() {
    let fixture = DatabaseFixture::new().await;
    let producer = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let mut handles = Vec::new();
    let due = SystemTime::now() + Duration::from_secs(2);
    for _ in 0..4 {
        handles.push(
            producer
                .service
                .submit_at(
                    Probe {
                        wait: true,
                        failures: 0,
                    },
                    due,
                    options(),
                )
                .await
                .unwrap(),
        );
    }
    producer.service.shutdown().await.unwrap();
    let store = FaultStore::new(fixture.reconnect().await);
    store.claim_limit.store(1, Ordering::Release);
    let mut config = settings();
    config.running_concurrency = 4;
    config.graph_per_root_in_flight = 4;
    config.scheduling_enabled = false;
    config.storage_lease_duration = Duration::from_secs(6);
    config.storage_poll_interval = Duration::from_secs(1);
    let executor = Host::with_settings(store, 2, config).await;
    until(|| !executor.state.attempts.lock().unwrap().is_empty()).await;
    let filled = tokio::time::timeout(Duration::from_millis(500), async {
        until(|| executor.state.attempts.lock().unwrap().len() == 4).await;
    })
    .await;
    executor.state.gate.add_permits(4);
    for handle in handles {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), settled(&handle))
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &TaskOutcome::Succeeded((2, 0))
        );
    }
    executor.service.shutdown().await.unwrap();
    filled.expect("领取到部分任务后，空闲执行槽不能等待下一轮 1 秒 storage poll");
}

#[tokio::test]
async fn pending_result_waiters_do_not_steal_admission_wakes_or_read_unrelated_completions() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.running_concurrency = 2;
    config.graph_per_root_in_flight = 2;
    config.storage_lease_duration = Duration::from_secs(30);
    config.storage_poll_interval = Duration::from_secs(5);
    let host = Host::with_settings(store.clone(), 7, config).await;
    let blocked = host
        .service
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let waiting = blocked.clone();
    let waiter = tokio::spawn(async move { settled(&waiting).await });
    until(|| {
        store
            .inspections
            .lock()
            .unwrap()
            .get(&blocked.id())
            .copied()
            .unwrap_or(0)
            >= 2
    })
    .await;
    let before = store.inspections.lock().unwrap()[&blocked.id()];
    tokio::time::timeout(Duration::from_secs(2), async {
        for _ in 0..16 {
            let task = host
                .service
                .submit(
                    Probe {
                        wait: false,
                        failures: 0,
                    },
                    InstanceTrigger::Now,
                    options(),
                )
                .await
                .unwrap();
            assert_eq!(
                settled(&task).await.unwrap().as_ref(),
                &TaskOutcome::Succeeded((7, 0))
            );
        }
    })
    .await
    .expect("已有结果等待者不能让新任务等待 5 秒 idle poll");
    assert_eq!(store.inspections.lock().unwrap()[&blocked.id()], before);
    host.state.gate.add_permits(1);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((7, 0))
    );
    host.service.shutdown().await.unwrap();
}
