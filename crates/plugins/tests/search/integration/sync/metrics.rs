use crate::support::{until, until_async};
use crate::sync::engine::BatchFault;
use crate::sync::import::seed;
use crate::sync::relay::insert_many;
use crate::sync::support::{settings, sqlite, Item};
use kxed_core::plugin::PluginStopSignal;
use kxed_plugins::seaorm::sea_orm::sea_query::Table;
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::search::sync::{self, ImportOptions, SyncRelay, SyncSettings};
use kxed_plugins::search::Searchable;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn sample(handle: &PrometheusHandle, name: &str, labels: &str) -> Option<f64> {
    let prefix = format!("{name}{{{labels}}} ");
    handle
        .render()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
        .map(|value| value.trim().parse().unwrap())
}

/// relay 每轮结束刷新积压指标：引擎不可达时积压与延迟可见，送达后归零。
#[tokio::test]
async fn lag_and_outcome_metrics_follow_the_backlog() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    fixture.engine.fail_batches(BatchFault::Unavailable, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    tokio::time::sleep(Duration::from_millis(30)).await;

    let relay = fixture.relay().with_status_interval(Duration::ZERO);
    relay.run_once().await.unwrap();
    let index = "index=\"sync_items\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending_rows", index),
        Some(2.0)
    );
    let lag = sample(&handle, "kxed_search_sync_lag_seconds", index).unwrap();
    assert!(lag >= 0.03, "lag {lag}");
    let unavailable = "index=\"sync_items\",outcome=\"unavailable\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_operations_total", unavailable),
        Some(2.0)
    );

    tokio::time::sleep(Duration::from_millis(60)).await;
    let report = relay.run_once().await.unwrap();
    assert_eq!(report.applied, 2);
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending_rows", index),
        Some(0.0)
    );
    assert_eq!(
        sample(&handle, "kxed_search_sync_lag_seconds", index),
        Some(0.0)
    );
    let applied = "index=\"sync_items\",outcome=\"applied\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_operations_total", applied),
        Some(2.0)
    );
    let batches = handle.render().lines().find_map(|line| {
        line.strip_prefix("kxed_search_sync_batches_total ")
            .map(str::to_owned)
    });
    assert_eq!(batches.as_deref(), Some("2"));
}

/// 本轮截止时放弃的 key 计入 `outcome="abandoned"`，与其他 outcome 一样可见。
#[tokio::test]
async fn keys_abandoned_at_the_round_deadline_are_counted() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    fixture.engine.fail_batches(BatchFault::Hang, 1);
    fixture.insert(1, "one").await;
    let short = SyncSettings {
        lease: Duration::from_millis(400),
        ..settings()
    };
    let relay = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    assert_eq!(relay.run_once().await.unwrap().abandoned, 1);
    let abandoned = "index=\"sync_items\",outcome=\"abandoned\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_operations_total", abandoned),
        Some(1.0)
    );
}

/// 积压统计按间隔节流，批满连续领取与空闲轮询均跳过逐轮全表扫描。
#[tokio::test]
async fn backlog_refresh_is_throttled_on_every_round() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    for id in 1..=3 {
        fixture.insert(id, "item").await;
    }
    let single = SyncSettings {
        batch_size: 1,
        ..settings()
    };
    let relay = SyncRelay::new(fixture.handle(single), fixture.registry.clone());
    let index = "index=\"sync_items\"";
    for _ in 0..3 {
        assert_eq!(relay.run_once().await.unwrap().claimed, 1);
        assert_eq!(
            sample(&handle, "kxed_search_sync_pending_rows", index),
            Some(2.0)
        );
    }
    assert_eq!(relay.run_once().await.unwrap().claimed, 0);
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending_rows", index),
        Some(2.0)
    );

    let eager = SyncRelay::new(fixture.handle(settings()), fixture.registry.clone())
        .with_status_interval(Duration::ZERO);
    assert_eq!(eager.run_once().await.unwrap().claimed, 0);
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending_rows", index),
        Some(0.0)
    );
}

/// 积压统计失败同样按间隔节流，不在每个成功轮次重跑；统计成功时间只在成功时更新。
/// 一行 `created_at` 不是整数的 outbox 行让统计解码失败，SQLite 的动态类型才允许写入它。
#[tokio::test]
async fn a_failing_backlog_refresh_is_throttled_and_tracked() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    let broken = format!(
        "INSERT INTO {} (id, index_name, item_key, created_at, lease_owner, lease_until) \
         VALUES (1, 'broken', 'x', 'not a number', 'elsewhere', 9000000000000000)",
        sync::OUTBOX_TABLE
    );
    fixture.db.execute_unprepared(&broken).await.unwrap();
    let relay = fixture
        .relay()
        .with_status_interval(Duration::from_millis(500));
    for _ in 0..3 {
        relay.run_once().await.unwrap();
    }
    let failures = "kxed_search_sync_status_failure_total";
    let success = "kxed_search_sync_status_last_success_timestamp_seconds";
    assert_eq!(sample_plain(&handle, failures), Some(1.0));
    assert_eq!(sample_plain(&handle, success), None);

    let repair = format!(
        "DELETE FROM {} WHERE index_name = 'broken'",
        sync::OUTBOX_TABLE
    );
    fixture.db.execute_unprepared(&repair).await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    relay.run_once().await.unwrap();
    assert_eq!(sample_plain(&handle, failures), Some(1.0));
    assert!(sample_plain(&handle, success).unwrap() > 1.0e9);
}

/// 轮次失败计数与最近成功时间：数据库故障期间积压指标保持上一采样值，失败计数与最近成功时间持续反映异常。
#[tokio::test]
async fn relay_round_failures_and_last_success_are_exported() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    let relay = fixture.relay();
    relay.run_once().await.unwrap();
    let success = "kxed_search_sync_relay_last_success_timestamp_seconds";
    let first = sample_plain(&handle, success).unwrap();
    assert!(first > 1.0e9, "{first}");

    let drop = Table::drop().table(sync::OUTBOX_TABLE).to_owned();
    fixture.db.execute(&drop).await.unwrap();
    assert!(relay.run_once().await.is_err());
    assert!(relay.run_once().await.is_err());
    let failures = "kxed_search_sync_relay_round_failure_total";
    assert_eq!(sample_plain(&handle, failures), Some(2.0));
    assert_eq!(sample_plain(&handle, success), Some(first));

    sync::migrate(&fixture.db).await.unwrap();
    fixture.insert(1, "one").await;
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    assert!(sample_plain(&handle, success).unwrap() >= first);
    assert_eq!(fixture.keys().await, ["1"]);
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        0
    );
}

/// 第几轮之前的退避总和足以区分按连续轮数退避与每个轮询间隔重试一次。
const BACKED_OFF_ROUNDS: u32 = 7;

/// 第 `BACKED_OFF_ROUNDS` 轮之前循环至少按 `backoff(1..)` 各睡了一次；负载只会让它更晚到达。
fn backed_off(settings: &SyncSettings) -> Duration {
    (1..BACKED_OFF_ROUNDS)
        .map(|round| settings.backoff(round))
        .sum()
}

/// 数据库持续故障时托管循环按连续失败轮数退避，而不是每个轮询间隔重试一次。
#[tokio::test]
async fn failing_rounds_back_off_in_the_managed_loop() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    let remove = Table::drop().table(sync::OUTBOX_TABLE).to_owned();
    fixture.db.execute(&remove).await.unwrap();
    let patient = SyncSettings {
        poll_interval: Duration::from_millis(10),
        max_backoff: Duration::from_secs(1),
        ..settings()
    };
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(patient),
        fixture.registry.clone(),
    ));
    let (_signal, stop) = PluginStopSignal::new();
    let started = Instant::now();
    let task = tokio::spawn(relay.clone().run(stop));
    let failures = "kxed_search_sync_relay_round_failure_total";
    until("the failing rounds to accumulate", || {
        sample_plain(&handle, failures) >= Some(f64::from(BACKED_OFF_ROUNDS))
    })
    .await;
    assert!(!task.is_finished(), "the loop runs until stopped");
    assert!(started.elapsed() >= backed_off(&patient));
    task.abort();
}

/// 引擎整体不可达时托管循环即使每轮领满一批也按连续停滞轮数退避，提交批次的节奏不随积压加快；恢复后全部送达，没有 dead letter。
#[tokio::test]
async fn an_unreachable_engine_slows_the_managed_loop() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    insert_many(&fixture, 200).await;
    fixture.engine.fail_batches(BatchFault::Unavailable, 1_000);
    let patient = SyncSettings {
        batch_size: 5,
        poll_interval: Duration::from_millis(10),
        max_backoff: Duration::from_secs(1),
        ..settings()
    };
    let relay = Arc::new(SyncRelay::new(
        fixture.handle(patient),
        fixture.registry.clone(),
    ));
    let (signal, stop) = PluginStopSignal::new();
    let started = Instant::now();
    let task = tokio::spawn(relay.clone().run(stop));
    // 首批不可达后跳过余下分片发送，每轮恰好计一个批次。
    until("the stalled rounds to accumulate", || {
        sample_plain(&handle, "kxed_search_sync_batches_total")
            >= Some(f64::from(BACKED_OFF_ROUNDS))
    })
    .await;
    assert!(started.elapsed() >= backed_off(&patient));
    signal.cancel();
    task.await.unwrap().unwrap();

    fixture.engine.clear_batch_faults();
    until_async("every row to be delivered", async || {
        relay.run_once().await.unwrap();
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending
            == 0
    })
    .await;
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
    assert_eq!(fixture.keys().await.len(), 200);
}

/// 调用方在一页写入引擎期间丢弃导入：这一页在独立 task 里提交后照常计入扫描行数。
#[tokio::test]
async fn a_dropped_import_page_still_counts_its_rows() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    seed(&fixture, 1..=2).await;
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    let import = fixture.search.import::<Item>(ImportOptions::default());
    tokio::select! {
        biased;
        () = fixture.engine.paused() => {}
        report = import => panic!("the import finished while its page was paused: {report:?}"),
    }
    fixture.engine.resume();
    let index = "index=\"sync_items\"";
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while sample(&handle, "kxed_search_import_rows_total", index) != Some(2.0) {
        assert!(
            Instant::now() < deadline,
            "the dropped page was not counted"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn sample_plain(handle: &PrometheusHandle, name: &str) -> Option<f64> {
    let prefix = format!("{name} ");
    handle
        .render()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
        .map(|value| value.trim().parse().unwrap())
}
