use super::service_support::{until, UNTESTED_LEASE};
use super::support::{DatabaseFixture, UNTESTED_DEADLINE};
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::{CancelOutcome, RetryPolicy, TaskFailure, TaskOutcome, TaskSettings};
use settle::settle_while_progressing;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use support::{result, single_slot, Batch, Fold, Host, Pause, Summary};

pub(super) mod batch;
mod capacity;
mod linked;
pub(super) mod settle;
pub(super) use crate::storage_contract::graph_service_support as support;
mod triggers;
mod wake;

/// 停机交还后由另一进程接手的用例不测期限：停机与读取都不能因满载下的单次存储往返超时而失败。
fn untimed_single_slot() -> TaskSettings {
    let mut settings = single_slot();
    settings.storage_lease_duration = UNTESTED_LEASE;
    settings.control_timeout = Some(UNTESTED_DEADLINE);
    settings
}

#[tokio::test]
async fn concurrent_graphs_make_progress_with_one_database_connection() {
    use kxed_task::storage::{SqlTaskStore, SqlTaskStoreConfig};
    let fixture = DatabaseFixture::new().await;
    let config = SqlTaskStoreConfig {
        url: fixture.url.clone().into(),
        namespace: fixture.namespace.clone(),
        max_connections: 1,
        ..Default::default()
    };
    let store = SqlTaskStore::connect(&config).await.unwrap();
    let mut settings = super::service_support::settings();
    settings.concurrency = 4;
    settings.map_per_root_in_flight = 4;
    // 被测约束：单连接上所有调用排队，控制期限必须低于连接池的 acquire 上限，自锁才会表现为控制期限超时而不是取连接超时。
    settings.control_timeout = Some(config.connect_timeout * 3 / 5);
    settings.storage_lease_duration = UNTESTED_LEASE;
    settings.storage_poll_interval = Some(Duration::from_millis(1));
    let host = Host::new(Arc::new(store.clone()), 1, settings).await;
    let mut handles = Vec::new();
    for _ in 0..8 {
        handles.push(
            host.service
                .submit(Fold::new(16))
                .max_result(512)
                .await
                .unwrap(),
        );
    }
    // child 按随机 TaskId 跨图交错领取，每张图约在整批结束时才完成，总耗时取决于单连接吞吐而非合同。
    // 合同是不死锁：每次存储调用受 control_timeout 约束且结尾断言存储错误为 0，进度在 EVENT_LIMIT 内不动才算停滞。
    let (stages, children) = (host.stages.clone(), host.children.clone());
    let outcomes = settle_while_progressing(&handles, EVENT_LIMIT, || {
        [
            &stages.maps,
            &stages.emitted,
            &stages.reducers,
            &children.finished,
        ]
        .iter()
        .map(|counter| counter.load(Ordering::Acquire))
        .sum()
    })
    .await;
    for outcome in outcomes {
        let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
            panic!("{outcome:?}");
        };
        assert_eq!(summary.offset, 110);
        assert_eq!(summary.children.len(), 16);
        for (ordinal, child) in summary.children.iter().enumerate() {
            assert_eq!(child, &(ordinal.to_string(), 1, 1));
        }
    }
    assert_eq!(host.stages.maps.load(Ordering::Acquire), 8);
    assert_eq!(host.stages.reducers.load(Ordering::Acquire), 8);
    assert_eq!(host.children.finished.load(Ordering::Acquire), 128);
    host.service.shutdown().await.unwrap();
    for line in host.service.render_metrics().lines().filter(|line| {
        line.starts_with("kxed_task_storage_error_total{")
            || [
                "kxed_task_running_items ",
                "kxed_task_roots ",
                "kxed_task_children ",
            ]
            .iter()
            .any(|name| line.starts_with(name))
    }) {
        assert!(line.ends_with(" 0"), "{line}");
    }
    store.close().await.unwrap();
}

#[tokio::test]
async fn one_execution_ready_and_result_slot_completes_map_and_map_reduce() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let fold = host
        .service
        .submit(Fold::new(3))
        .max_result(512)
        .await
        .unwrap();
    assert_eq!(
        result(&fold).await.as_ref(),
        &TaskOutcome::Succeeded(Summary {
            offset: 110,
            children: vec![("0".into(), 1, 1), ("1".into(), 1, 1), ("2".into(), 1, 1)],
        })
    );
    let map = host
        .service
        .submit(Batch {
            children: 3,
            failures: 1,
            seal: true,
        })
        .max_result(512)
        .key("batch-retry")
        .retry(RetryPolicy::fixed(2, Duration::from_millis(10)).idempotent())
        .await
        .unwrap();
    let outcome = result(&map).await;
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        (report.accepted, report.succeeded, report.attempts),
        (3, 3, 6)
    );
    assert_eq!(host.children.finished.load(Ordering::Acquire), 6);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn mapper_replay_reuses_children_before_and_after_seal() {
    for pause in [Pause::Map, Pause::Sealed] {
        let fixture = DatabaseFixture::new().await;
        let first = Host::new(Arc::new(fixture.store.clone()), 1, untimed_single_slot()).await;
        let mut task = Fold::new(3);
        task.pause = pause;
        let handle = first.service.submit(task).max_result(512).await.unwrap();
        until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
        first.service.shutdown().await.unwrap();
        let second = Host::new(
            Arc::new(fixture.reconnect().await),
            2,
            untimed_single_slot(),
        )
        .await;
        let handle = second
            .service
            .lookup_task::<Fold>(handle.id())
            .await
            .unwrap();
        let outcome = result(&handle).await;
        let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
            panic!("{outcome:?}")
        };
        assert_eq!(summary.offset, 110);
        assert_eq!(
            summary
                .children
                .iter()
                .map(|child| child.0.as_str())
                .collect::<Vec<_>>(),
            vec!["0", "1", "2"]
        );
        assert_eq!(second.stages.maps.load(Ordering::Acquire), 1);
        assert_eq!(
            first.children.finished.load(Ordering::Acquire)
                + second.children.finished.load(Ordering::Acquire),
            3
        );
        second.service.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn shutdown_releases_a_paused_root_for_immediate_handoff() {
    use kxed_task::storage::TaskStore;
    let fixture = DatabaseFixture::new().await;
    let settings = untimed_single_slot();
    let first = Host::new(Arc::new(fixture.store.clone()), 1, settings.clone()).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Map;
    let handle = first.service.submit(task).max_result(512).await.unwrap();
    until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
    first.service.shutdown().await.unwrap();
    let root = fixture
        .store
        .inspect(handle.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert!(root.lease.is_none());
    let second = Host::new(Arc::new(fixture.reconnect().await), 2, settings).await;
    let handle = second
        .service
        .lookup_task::<Fold>(handle.id())
        .await
        .unwrap();
    let outcome = result(&handle).await;
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(_)),
        "{outcome:?}"
    );
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn reducer_restart_restores_post_map_state_and_replays_already_read_children() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1, untimed_single_slot()).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Reduce;
    let handle = first.service.submit(task).max_result(512).await.unwrap();
    until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
    first.service.shutdown().await.unwrap();
    let second = Host::new(
        Arc::new(fixture.reconnect().await),
        2,
        untimed_single_slot(),
    )
    .await;
    let handle = second
        .service
        .lookup_task::<Fold>(handle.id())
        .await
        .unwrap();
    assert_eq!(
        result(&handle).await.as_ref(),
        &TaskOutcome::Succeeded(Summary {
            offset: 110,
            children: vec![("0".into(), 1, 1), ("1".into(), 1, 1), ("2".into(), 1, 1)],
        })
    );
    assert_eq!(second.stages.maps.load(Ordering::Acquire), 0);
    assert_eq!(second.children.finished.load(Ordering::Acquire), 0);
    assert_eq!(second.stages.reducers.load(Ordering::Acquire), 1);
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn unsealed_and_oversized_mapper_states_have_distinct_terminal_failures() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let unsealed = host
        .service
        .submit(Batch {
            children: 2,
            failures: 0,
            seal: false,
        })
        .max_result(512)
        .await
        .unwrap();
    assert_eq!(
        result(&unsealed).await.as_ref(),
        &TaskOutcome::Failed(TaskFailure::MapNotSealed)
    );
    let mut growing = Fold::new(2);
    growing.grow = true;
    let growing = host.service.submit(growing).max_result(512).await.unwrap();
    assert_eq!(
        result(&growing).await.as_ref(),
        &TaskOutcome::Failed(TaskFailure::MapperStateTooLarge { limit: 256 })
    );
    assert_eq!(host.stages.reducers.load(Ordering::Acquire), 0);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn another_instance_cancels_a_mapping_root_and_its_pending_children() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Sealed;
    let handle = first.service.submit(task).max_result(512).await.unwrap();
    until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
    let second = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    let remote = second
        .service
        .lookup_task::<Fold>(handle.id())
        .await
        .unwrap();
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(result(&handle).await.as_ref(), &TaskOutcome::Cancelled);
    first.service.shutdown().await.unwrap();
    second.service.shutdown().await.unwrap();
}
