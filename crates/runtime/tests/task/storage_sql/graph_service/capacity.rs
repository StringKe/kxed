use super::super::service_support::{Probe, until};
use super::super::support::DatabaseFixture;
use super::support::{Fold, Host, Pause, result, single_slot};
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{CronSchedule, CronScheduleError, TaskOutcome, TaskSubmitError};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

fn bounded(bytes: usize) -> kxed_runtime::task::TaskSettings {
    let mut settings = single_slot();
    settings.map_total_bytes = bytes;
    settings.map_per_root_bytes = bytes;
    settings.map_child_payload_bytes = bytes;
    settings.map_child_result_bytes = bytes;
    settings
}

#[tokio::test]
async fn graph_capacity_is_checked_before_instance_and_cron_admission() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, bounded(1024)).await;
    assert_eq!(
        host.service
            .submit(Fold::new(1))
            .max_result(512)
            .await
            .unwrap_err(),
        TaskSubmitError::TooLarge
    );
    assert_eq!(
        host.service
            .schedule_cron(CronSchedule::parse("* * * * * *").unwrap(), Fold::new(1))
            .await
            .unwrap_err(),
        CronScheduleError::TooLarge
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn coordinator_memory_is_reserved_before_claiming_another_graph() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = bounded(8192);
    settings.result_items = 2;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, settings).await;
    let mut waiting = Fold::new(1);
    waiting.pause = Pause::Sealed;
    let first = host.service.submit(waiting).max_result(512).await.unwrap();
    until(|| host.stages.paused.load(Ordering::Acquire) == 1).await;
    let second = host
        .service
        .submit(Fold::new(1))
        .max_result(512)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        fixture
            .store
            .inspect(second.id())
            .await
            .unwrap()
            .found()
            .unwrap()
            .lease
            .is_none()
    );
    assert_eq!(host.stages.maps.load(Ordering::Acquire), 1);
    first.cancel().await.unwrap();
    assert!(matches!(
        result(&second).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_process_without_scheduling_admits_graphs_for_another_process_to_coordinate() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = single_slot();
    settings.scheduling_enabled = false;
    let producer = Host::new(Arc::new(fixture.store.clone()), 1, settings).await;
    let task = producer
        .service
        .submit(Fold::new(1))
        .max_result(512)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(producer.stages.maps.load(Ordering::Acquire), 0);
    assert!(
        fixture
            .store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap()
            .lease
            .is_none()
    );
    producer.service.shutdown().await.unwrap();
    let executor = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    assert!(matches!(
        result(&task).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    executor.service.shutdown().await.unwrap();
}

async fn paused_graph(fixture: &DatabaseFixture, children: usize) -> kxed_runtime::task::TaskId {
    let mut settings = single_slot();
    settings.map_per_root_children = children;
    let opener = Host::new(Arc::new(fixture.store.clone()), 1, settings).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Sealed;
    let handle = opener.service.submit(task).max_result(512).await.unwrap();
    until(|| opener.stages.paused.load(Ordering::Acquire) == 1).await;
    opener.service.shutdown().await.unwrap();
    handle.id()
}

#[tokio::test]
async fn a_graph_opened_with_a_larger_per_root_limit_is_coordinated_by_a_smaller_process() {
    let fixture = DatabaseFixture::new().await;
    let id = paused_graph(&fixture, 64).await;
    let smaller = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    let handle = smaller.service.lookup_task::<Fold>(id).await.unwrap();
    assert!(matches!(
        result(&handle).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    smaller.service.shutdown().await.unwrap();
}

/// 本机容纳不下而持有的 root 在 drain 开始时立即放回，drain 不等这一个租约期。
#[tokio::test]
async fn a_draining_process_hands_back_a_root_it_cannot_hold_without_waiting_a_lease() {
    let fixture = DatabaseFixture::new().await;
    let id = paused_graph(&fixture, 4096).await;
    let opener = fixture
        .store
        .inspect(id)
        .await
        .unwrap()
        .found()
        .unwrap()
        .lease;
    let mut settings = bounded(256 * 1024);
    settings.storage_lease_duration = Duration::from_secs(30);
    let small = Host::new(Arc::new(fixture.reconnect().await), 2, settings).await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let lease = fixture
                .store
                .inspect(id)
                .await
                .unwrap()
                .found()
                .unwrap()
                .lease;
            if lease.is_some_and(|lease| opener.is_none_or(|opener| opener.owner != lease.owner)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the smaller process claims the root");
    small
        .service
        .drain_for(Duration::from_secs(3))
        .await
        .expect("the root is handed back when the drain starts");
    assert!(
        fixture
            .store
            .inspect(id)
            .await
            .unwrap()
            .found()
            .unwrap()
            .lease
            .is_none()
    );
    assert_eq!(small.stages.reducers.load(Ordering::Acquire), 0);
    small.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_graph_beyond_the_local_memory_budget_is_released_without_stopping_the_process() {
    let fixture = DatabaseFixture::new().await;
    let id = paused_graph(&fixture, 4096).await;
    let opener = fixture
        .store
        .inspect(id)
        .await
        .unwrap()
        .found()
        .unwrap()
        .lease;
    let settings = bounded(256 * 1024);
    let lease_duration = settings.storage_lease_duration;
    let small = Host::new(Arc::new(fixture.reconnect().await), 2, settings).await;
    let mut claims: Vec<(u64, Instant)> = Vec::new();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while claims.len() < 2 {
            if let Some(lease) = fixture
                .store
                .inspect(id)
                .await
                .unwrap()
                .found()
                .unwrap()
                .lease
            {
                if opener.is_none_or(|opener| opener.owner != lease.owner)
                    && claims
                        .last()
                        .is_none_or(|(generation, _)| *generation != lease.generation)
                {
                    claims.push((lease.generation, Instant::now()));
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a root the process cannot hold must be released for another claim");
    // 放回前至少持有一个租约期；减半只扣除首次领取的观察延迟，轮询间隔级的放回远小于它。
    assert!(claims[1].1 - claims[0].1 >= lease_duration / 2);
    let probe = small
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .await
        .unwrap();
    assert!(matches!(
        result(&probe).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    assert_eq!(small.stages.reducers.load(Ordering::Acquire), 0);
    small.service.shutdown().await.unwrap();
    let mut large = single_slot();
    large.map_per_root_children = 4096;
    let executor = Host::new(Arc::new(fixture.reconnect().await), 3, large).await;
    let handle = executor.service.lookup_task::<Fold>(id).await.unwrap();
    assert!(matches!(
        result(&handle).await.as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    executor.service.shutdown().await.unwrap();
}
