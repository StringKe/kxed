use super::super::service_support::{settings, settled, until, Host, Probe};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::storage::TaskStore;
use kxed_task::{TaskOutcome, TaskStatus};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn transient_renewal_failures_are_retried_without_abandoning_the_attempt() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_renewals.store(3, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let task = host
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| store.fail_renewals.load(Ordering::Acquire) == 0).await;
    // 失败之后存储再确认一次续租，证明这次执行仍持有租约；租约若已丢失被重领，attempt 与撤销计数会先变。
    let confirmed = store.confirmed_renewals.load(Ordering::Acquire);
    until(|| store.confirmed_renewals.load(Ordering::Acquire) > confirmed).await;
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    assert_eq!(host.state.dropped.load(Ordering::Acquire), 0);
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(record.status, TaskStatus::Running);
    assert!(record.lease.is_some());
    host.state.gate.add_permits(1);
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    host.service.shutdown().await.unwrap();
}

/// 执行期间的存储读负载只来自续租：没有完成提示时不按 poll interval 逐任务查询记录。
#[tokio::test]
async fn a_running_task_does_not_inspect_its_record_between_renewals() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    let task = host
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let renewed = || store.confirmed_renewals.load(Ordering::Acquire);
    until(|| renewed() >= 1).await;
    let inspections = || {
        store
            .inspections
            .lock()
            .unwrap()
            .get(&task.id())
            .copied()
            .unwrap_or(0)
    };
    let before = inspections();
    let mark = renewed();
    until(|| renewed() >= mark + 2).await;
    assert_eq!(inspections(), before);
    host.state.gate.add_permits(1);
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    host.service.shutdown().await.unwrap();
}

/// 续租始终未确认时，挂起的 handler 在本地租期到点即被撤销，不拖到下一次续租退避之后与接管者重叠。
/// 本地租期从领取请求发出前起算，早于存储租期到期，接管者只能在存储租期到期后领到，所以接管者开始时旧 handler 必须已经撤销。
#[tokio::test]
async fn a_pending_handler_is_revoked_when_its_unconfirmed_lease_expires() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_renewals.store(usize::MAX, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_millis(1000);
    config.storage_poll_interval = Some(Duration::from_millis(300));
    config.control_deadline = Some(Duration::from_millis(300));
    let host = Host::with_settings(store.clone(), 1, config).await;
    host.service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let taker = Host::new(store.clone(), 2).await;
    let attempts = |host: &Host| host.state.attempts.lock().unwrap().len();
    until(|| attempts(&host) + attempts(&taker) >= 2).await;
    assert!(
        host.state.dropped.load(Ordering::Acquire) >= 1,
        "the revoked handler was still running when the task was claimed again"
    );
    taker.service.shutdown().await.unwrap();
    host.service.shutdown().await.unwrap();
}

/// drain 不延长租约：续租一直未确认时，正在 drain 的 owner 照样在本地租期到点撤销 handler 并交还，
/// 另一进程按接管重跑这次 attempt，drain 随之返回；执行是至少一次，结算只有接管方的一次。
#[tokio::test]
async fn a_draining_owner_whose_renewals_stay_unconfirmed_hands_the_attempt_over() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_renewals.store(usize::MAX, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_millis(1000);
    config.control_deadline = Some(Duration::from_millis(300));
    let host = Host::with_settings(store.clone(), 1, config).await;
    let task = host
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let service = host.service.clone();
    let drain = tokio::spawn(async move { service.drain_for(EVENT_LIMIT).await });
    let taker = Host::new(std::sync::Arc::new(fixture.store.clone()), 2).await;
    taker.state.gate.add_permits(1);
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((2, 1)));
    assert_eq!(drain.await.unwrap(), Ok(()));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    assert_eq!(host.state.finished.load(Ordering::Acquire), 0);
    assert_eq!(host.state.dropped.load(Ordering::Acquire), 1);
    assert_eq!(*taker.state.attempts.lock().unwrap(), vec![1]);
    taker.service.shutdown().await.unwrap();
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unconfirmed_renewal_retries_before_the_next_idle_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(9);
    config.storage_poll_interval = Some(Duration::from_secs(3));
    let retried = kxed_core::testing::geometric_midpoint(
        config.control_deadline(),
        config.storage_poll_interval(),
    );
    let host = Host::with_settings(store.clone(), 1, config).await;
    let task = host
        .service
        .submit(Probe {
            wait: true,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    store.fail_renewals.store(2, Ordering::Release);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while store.fail_renewals.load(Ordering::Acquire) == 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(retried, async {
        while store.fail_renewals.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("续租未确认后必须短退避重试，不能等待 3 秒 idle poll");
    host.state.gate.add_permits(1);
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    host.service.shutdown().await.unwrap();
}
