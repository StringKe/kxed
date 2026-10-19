//! 一个 relay 先与业务库、再与 Elasticsearch 分区超过三倍租约，其余 relay 与父进程的链路不变。宿主机上的 relay 进程
//! 对容器而言是同一个源地址，容器内的 iptables 无法只隔离其中一个，所以被隔离的 relay 经 `proxy::Link` 连接。

use super::proxy::Link;
use super::{
    assert_index_matches, drained, setup, teardown, wall_seconds, Churn, Endpoints, Relays, LEASE,
};
use crate::support::until;

const VICTIM: usize = 0;
const FAILURES: &str = "kxed_search_sync_relay_round_failure_total";
const OPS: &str = "kxed_search_sync_operations_total";
const LAST_SUCCESS: &str = "kxed_search_sync_relay_last_success_timestamp_seconds";

/// 被隔离的 relay 因引擎不可达而退避或在本轮截止时放弃的 key 数。
fn unreachable_writes(relays: &Relays) -> f64 {
    relays.metric(VICTIM, OPS, "outcome=\"unavailable\"")
        + relays.metric(VICTIM, OPS, "outcome=\"abandoned\"")
}

/// 分区期间其余 relay 接手被隔离者租走的行并排空积压；被隔离的 relay 与业务库分区时没有新的成功写入、轮次失败计数增长，
/// 恢复后不重启即再次成功完成轮次；与引擎分区时按不可达退避。全程没有 dead letter，每个阶段结束时索引与业务表逐行一致。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL and KXED_TEST_SEARCH_ELASTICSEARCH_URL"]
async fn relays_survive_partitions_from_the_database_and_the_engine() {
    let ends = Endpoints::from_env("kxed_search_part", "kxedn");
    let (db, search) = setup(&ends).await;
    let database = Link::open(&ends.database).await;
    let engine = Link::open(&ends.engine).await;
    let victim = Endpoints {
        database: database.route(&ends.database),
        engine: engine.route(&ends.engine),
        ..ends.clone()
    };
    let relays = Relays::spawn(&[victim, ends.clone(), ends.clone()]);
    let mut churn = Churn::new();
    churn.run_for(&db, &search, LEASE).await;
    drained(&search, "the initial backlog to drain").await;

    let failures = relays.metric(VICTIM, FAILURES, "");
    database.partition();
    // 分区前已领取的一轮最晚在一个租约后结束，它在引擎上的成功写入先计数、后结算，基线取在两个租约之后。
    churn.run_for(&db, &search, LEASE * 2).await;
    let applied = relays.metric(VICTIM, OPS, "outcome=\"applied\"");
    churn.run_for(&db, &search, LEASE * 2).await;
    drained(
        &search,
        "the other relays to drain while the victim is cut off from the database",
    )
    .await;
    assert_eq!(
        relays.metric(VICTIM, OPS, "outcome=\"applied\""),
        applied,
        "the victim settled rows while cut off from the database"
    );
    until("the victim's failed rounds to be counted", || {
        relays.metric(VICTIM, FAILURES, "") > failures
    })
    .await;
    assert_index_matches(&db, &search).await;
    let healed = wall_seconds();
    database.heal();
    until(
        "the victim to finish a round after the database partition heals",
        || relays.metric(VICTIM, LAST_SUCCESS, "") > healed,
    )
    .await;

    let unreachable = unreachable_writes(&relays);
    engine.partition();
    churn.run_for(&db, &search, LEASE * 3).await;
    drained(
        &search,
        "the other relays to drain while the victim is cut off from the engine",
    )
    .await;
    until("the victim to back off its unreachable writes", || {
        unreachable_writes(&relays) > unreachable
    })
    .await;
    assert_index_matches(&db, &search).await;
    engine.heal();
    churn.run_for(&db, &search, LEASE).await;
    drained(&search, "the backlog to drain after both partitions heal").await;
    assert_index_matches(&db, &search).await;
    drop(relays);
    teardown(&ends, &search).await;
}
