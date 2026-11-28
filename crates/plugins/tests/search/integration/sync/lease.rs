use crate::support::{until, until_async};
use crate::sync::engine::{BatchFault, FaultEngine, KeyFault};
use crate::sync::metrics::sample;
use crate::sync::support::{settings, Fixture, Item};
use kxed_plugins::seaorm::sea_orm::{sqlx, ConnectionTrait, Statement, TransactionTrait};
use kxed_plugins::search::sync::{SyncRelay, SyncSettings, OUTBOX_TABLE};
use kxed_plugins::search::{SearchError, Searchable};
use metrics_exporter_prometheus::PrometheusBuilder;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 结算晚于租约被接手：仍由本令牌持有的行删除 0 行，不为它写 dead letter，行留给接手者处理。
pub async fn a_taken_over_lease_settles_no_dead_letter(fixture: &Fixture) {
    fixture.engine.fail_key("1", KeyFault::Failed, 1);
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    fixture.insert(1, "one").await;
    let relay = Arc::new(fixture.relay());
    let round = tokio::spawn({
        let relay = relay.clone();
        async move { relay.run_once().await }
    });
    fixture.engine.paused().await;
    let takeover = format!("UPDATE {OUTBOX_TABLE} SET lease_owner = 'another relay'");
    fixture
        .db
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            takeover,
        ))
        .await
        .unwrap();
    fixture.engine.resume();
    round.await.unwrap().unwrap();

    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (1, 0));
}

/// 同一批 dead letter 里只有部分 key 被接手：整批删除行数不符时退回逐 key，只为仍持有的 key 写 dead letter，被接手的行原样留给接手者。
pub async fn a_partly_taken_over_batch_dead_letters_only_held_keys(fixture: &Fixture) {
    fixture.engine.fail_key("1", KeyFault::Failed, 1);
    fixture.engine.fail_key("2", KeyFault::Failed, 1);
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    let relay = Arc::new(fixture.relay());
    let round = tokio::spawn({
        let relay = relay.clone();
        async move { relay.run_once().await }
    });
    fixture.engine.paused().await;
    let takeover =
        format!("UPDATE {OUTBOX_TABLE} SET lease_owner = 'another relay' WHERE item_key = '2'");
    fixture
        .db
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            takeover,
        ))
        .await
        .unwrap();
    fixture.engine.resume();
    round.await.unwrap().unwrap();

    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (1, 1));
    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, 10)
        .await
        .unwrap();
    let keys: Vec<&str> = letters.iter().map(|letter| letter.key.as_str()).collect();
    assert_eq!(keys, ["1"]);
}

/// 数据库语句卡在锁上时一轮以租约为界返回并交还租约，锁释放后照常投递。
pub async fn a_blocked_claim_is_bounded_by_the_lease(fixture: &Fixture) {
    let short = SyncSettings {
        lease: Duration::from_secs(1),
        ..settings()
    };
    fixture.insert(1, "one").await;
    let blocker = fixture.db.begin().await.unwrap();
    let lock = format!("UPDATE {OUTBOX_TABLE} SET attempts = attempts");
    blocker
        .execute_raw(Statement::from_string(
            fixture.db.get_database_backend(),
            lock,
        ))
        .await
        .unwrap();
    let relay = SyncRelay::new(fixture.handle(short), fixture.registry.clone());
    let started = Instant::now();
    let result = tokio::time::timeout(crate::support::EVENT_LIMIT, relay.run_once())
        .await
        .expect("the round is bounded by its lease");
    assert_eq!(result, Err(SearchError::Unavailable));
    let bound = kxed_core::testing::geometric_midpoint(short.lease, crate::support::EVENT_LIMIT);
    assert!(started.elapsed() < bound, "{:?}", started.elapsed());
    blocker.rollback().await.unwrap();
    delivered(fixture, &relay).await;
}

/// 行要等 outbox 记录的租约或退避到期才能重领，轮询而不按本机 sleep 等到期。
async fn delivered(fixture: &Fixture, relay: &SyncRelay<FaultEngine>) {
    until_async("the row to be delivered", async || {
        relay.run_once().await.unwrap();
        fixture.keys().await == ["1"]
    })
    .await;
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}

/// 回表遇到真实的 `SQLITE_BUSY` 时按不可达退避、退还本次领取，不把锁竞争算作变更的失败。
/// 回表等锁 1s 失败后 relay 先计 `outcome="unavailable"` 再结算，见到计数才放锁，结算在它的 1s 等锁内拿到锁。只在 SQLite 上成立。
#[tokio::test]
async fn a_busy_hydrate_does_not_consume_attempts() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = crate::sync::support::sqlite_rollback_journal().await;
    fixture.insert(1, "one").await;
    fixture.engine.pause_next_ensure();
    // 被测的是真实的 SQLITE_BUSY：回表等满 busy_timeout 才失败，同一连接上的结算又要在这段等锁时间内拿到锁。
    let search = fixture
        .busy_handle(settings(), Duration::from_secs(1))
        .await;
    let relay = Arc::new(SyncRelay::new(search, fixture.registry.clone()));
    let round = tokio::spawn({
        let relay = relay.clone();
        async move { relay.run_once().await }
    });
    fixture.engine.paused().await;
    let mut holder = fixture.lock_exclusively().await;
    fixture.engine.resume();
    let unavailable = "index=\"sync_items\",outcome=\"unavailable\"";
    until("the hydrate to fail on the held lock", || {
        sample(&handle, "kxed_search_sync_operations_total", unavailable) == Some(1.0)
    })
    .await;
    sqlx::query("ROLLBACK").execute(&mut holder).await.unwrap();
    let report = round.await.unwrap().unwrap();
    assert_eq!(
        (report.claimed, report.applied, report.dead_lettered),
        (1, 0, 0)
    );
    let backend = fixture.db.get_database_backend();
    let sql = format!("SELECT attempts FROM {OUTBOX_TABLE}");
    let rows = fixture
        .db
        .query_all_raw(Statement::from_string(backend, sql))
        .await
        .unwrap();
    let attempts: Vec<i32> = rows
        .iter()
        .map(|row| row.try_get_by_index::<i32>(0).unwrap())
        .collect();
    assert_eq!(attempts, [0]);
    delivered(&fixture, &relay).await;
}
