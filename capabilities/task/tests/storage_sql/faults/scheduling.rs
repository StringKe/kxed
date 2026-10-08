use super::{
    options, until, DatabaseFixture, FaultStore, Host, InstanceTrigger, Probe, TaskOutcome,
};
use crate::service_support::{settings, settled, EVENT_LIMIT};
use crate::support::wake_driven;
use kxed_core::testing::geometric_midpoint;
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
    // 第一批要等到期后的那次 poll；补满其余 3 个空槽是 3 次立即再领，每次在控制期限内完成，慢路径要等 20s poll。
    config.storage_lease_duration = Duration::from_secs(60);
    config.storage_poll_interval = Some(Duration::from_secs(20));
    let refilled = geometric_midpoint(
        config.control_deadline() * 3,
        config.storage_poll_interval(),
    );
    let executor = Host::with_settings(store, 2, config).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while executor.state.attempts.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("到期后的 poll 领取第一批");
    let filled = tokio::time::timeout(refilled, async {
        while executor.state.attempts.lock().unwrap().len() < 4 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    executor.state.gate.add_permits(4);
    for handle in handles {
        assert_eq!(
            tokio::time::timeout(EVENT_LIMIT, settled(&handle))
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &TaskOutcome::Succeeded((2, 0))
        );
    }
    executor.service.shutdown().await.unwrap();
    filled.expect("领取到部分任务后，空闲执行槽不能等待下一轮 storage poll");
}

#[tokio::test]
async fn a_claim_committed_after_its_deadline_releases_the_leases_it_took() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    store.delay_claim_reply_millis.store(
        config.control_deadline().as_millis() as u64 * 2,
        Ordering::Release,
    );
    let released = geometric_midpoint(config.control_deadline() * 2, config.storage_lease_duration);
    let host = Host::with_settings(store.clone(), 1, config).await;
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
    let outcome = tokio::time::timeout(released, settled(&task))
        .await
        .expect("超时领取拿到的租约必须释放，不能等 30 秒租期结束")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(store.delay_claim_reply_millis.load(Ordering::Acquire), 0);
    let metrics = host.service.render_metrics();
    assert!(metrics.contains("kxed_task_storage_errors_total{operation=\"claim\"}"));
    assert!(!metrics.contains("kxed_task_storage_errors_total{operation=\"claim\"} 0\n"));
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_lane_waits_for_its_timed_out_claim_before_claiming_again() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let config = settings();
    let deadline = config.control_deadline();
    store
        .slow_claim_millis
        .store(deadline.as_millis() as u64 * 3, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, config).await;
    tokio::time::sleep(deadline * 7).await;
    let metrics = host.service.render_metrics();
    assert!(metrics.contains("kxed_task_storage_errors_total{operation=\"claim\"}"));
    assert!(!metrics.contains("kxed_task_storage_errors_total{operation=\"claim\"} 0\n"));
    assert_eq!(store.max_claims_in_flight.load(Ordering::Acquire), 1);
    store.slow_claim_millis.store(0, Ordering::Release);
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
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(store.max_claims_in_flight.load(Ordering::Acquire), 1);
    host.service.shutdown().await.unwrap();
}

/// 连接黑洞让领取永不返回时，lane 最多停一个租期，之后照常领取，停机 drain 也能完成。
#[tokio::test]
async fn a_claim_that_never_returns_stops_its_lane_for_at_most_one_lease() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let config = settings();
    let lease = config.storage_lease_duration;
    store.slow_claim_millis.store(3_600_000, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, config).await;
    until(|| store.claims_in_flight.load(Ordering::Acquire) > 0).await;
    store.slow_claim_millis.store(0, Ordering::Release);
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
    let outcome = tokio::time::timeout(lease * 3, settled(&task))
        .await
        .expect("挂起的领取最多阻塞 lane 一个租期")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    tokio::time::timeout(lease * 3, host.service.shutdown())
        .await
        .expect("挂起的领取不能让 drain 永远等待")
        .unwrap();
}

/// 停机窗口短于租期时，挂起的领取不能让 drain 超时，后台领取也不能活过停机。
#[tokio::test]
async fn a_hung_claim_does_not_outlast_a_drain_window_shorter_than_the_lease() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    let window = config.control_deadline() * 5;
    store.slow_claim_millis.store(3_600_000, Ordering::Release);
    let host = Host::with_settings(store.clone(), 1, config).await;
    until(|| store.claims_in_flight.load(Ordering::Acquire) > 0).await;
    host.service
        .drain_for(window)
        .await
        .expect("挂起的领取不能占住短于租期的 drain 窗口");
    host.service.shutdown_for(window).await.unwrap();
    tokio::time::timeout(
        window,
        until(|| store.claims_in_flight.load(Ordering::Acquire) == 0),
    )
    .await
    .expect("停机后后台领取不能继续等到租期结束");
}

#[tokio::test]
async fn a_transient_claim_failure_retries_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.running_concurrency = 1;
    config.graph_per_root_in_flight = 1;
    let host = Host::with_settings(store.clone(), 7, wake_driven(config)).await;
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
    store.fail_claims.store(1, Ordering::Release);
    let queued = host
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
    host.state.gate.add_permits(1);
    tokio::time::timeout(EVENT_LIMIT, async {
        assert_eq!(
            settled(&blocked).await.unwrap().as_ref(),
            &TaskOutcome::Succeeded((7, 0))
        );
        assert_eq!(
            settled(&queued).await.unwrap().as_ref(),
            &TaskOutcome::Succeeded((7, 0))
        );
    })
    .await
    .expect("暂时性领取失败后必须短退避重试，不能等待 idle poll");
    assert_eq!(store.fail_claims.load(Ordering::Acquire), 0);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn pending_result_waiters_do_not_steal_admission_wakes_or_read_unrelated_completions() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.running_concurrency = 2;
    config.graph_per_root_in_flight = 2;
    let host = Host::with_settings(store.clone(), 7, wake_driven(config)).await;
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
    tokio::time::timeout(EVENT_LIMIT, async {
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
    .expect("已有结果等待者不能让新任务等待 idle poll");
    assert_eq!(store.inspections.lock().unwrap()[&blocked.id()], before);
    host.state.gate.add_permits(1);
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, waiter)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((7, 0))
    );
    host.service.shutdown().await.unwrap();
}
