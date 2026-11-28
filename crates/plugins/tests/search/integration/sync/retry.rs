use crate::support::until_async;
use crate::sync::engine::{BatchFault, KeyFault};
use crate::sync::support::{settings, Fixture, Item};
use kxed_core::testing::UNTESTED_LEASE;
use kxed_plugins::search::sync::{RelayReport, SyncRelay, SyncSettings, MAX_REPLAY_ROWS};
use kxed_plugins::search::Searchable;
use std::time::Duration;

/// 反复运行直到某一轮满足条件；每轮之间等待超过最大退避，让退避中的行重新可领取。
async fn run_until(
    relay: &SyncRelay<crate::sync::engine::FaultEngine>,
    rounds: usize,
    done: impl Fn(&RelayReport) -> bool,
) -> RelayReport {
    for _ in 0..rounds {
        let report = relay.run_once().await.unwrap();
        if done(&report) {
            return report;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    panic!("relay did not reach the expected state in {rounds} rounds");
}

/// 退避没有缩短的 API：一行用一小时退避证明退避中领不到，另一行用 1ms 退避证明到期后重试并送达。
pub async fn retryable_outcomes_back_off_then_apply(fixture: &Fixture) {
    let patient = SyncSettings {
        poll_interval: UNTESTED_LEASE,
        max_backoff: UNTESTED_LEASE,
        ..settings()
    };
    let waiting = SyncRelay::new(fixture.handle(patient), fixture.registry.clone());
    fixture.engine.fail_key("1", KeyFault::Retryable, 1);
    fixture.insert(1, "one").await;
    let first = waiting.run_once().await.unwrap();
    assert_eq!((first.retried, first.applied), (1, 0));
    let again = waiting.run_once().await.unwrap();
    assert_eq!(again.claimed, 0, "the row must wait out its backoff");

    let quick = SyncSettings {
        poll_interval: Duration::from_millis(1),
        ..settings()
    };
    let relay = SyncRelay::new(fixture.handle(quick), fixture.registry.clone());
    fixture.engine.fail_key("2", KeyFault::Retryable, 2);
    fixture.insert(2, "two").await;
    let first = relay.run_once().await.unwrap();
    assert_eq!((first.retried, first.applied), (1, 0));
    until_async("the backed-off row to be retried again", async || {
        relay.run_once().await.unwrap().retried == 1
    })
    .await;
    until_async("the row to apply after its second backoff", async || {
        relay.run_once().await.unwrap().applied == 1
    })
    .await;
    assert_eq!(fixture.keys().await, ["2"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (1, 0));
}

pub async fn failures_move_to_dead_letter_and_replay(fixture: &Fixture) {
    fixture.engine.fail_key("1", KeyFault::Failed, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!((report.applied, report.dead_lettered), (1, 1));

    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 1));
    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, 10)
        .await
        .unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0].key, "1");
    assert_eq!(letters[0].attempts, 1);
    assert!(
        letters[0].reason.contains("scripted failure"),
        "{}",
        letters[0].reason
    );
    assert_eq!(fixture.keys().await, ["2"]);

    let replay = fixture
        .search
        .replay_dead_letters(Item::INDEX, None, MAX_REPLAY_ROWS)
        .await;
    assert_eq!(
        (replay.replayed, replay.next, replay.interrupted),
        (1, None, None)
    );
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (1, 0));
    let replayed = fixture.relay().run_once().await.unwrap();
    assert_eq!(replayed.applied, 1);
    assert_eq!(fixture.keys().await, ["1", "2"]);
}

pub async fn retry_limit_moves_to_dead_letter(fixture: &Fixture) {
    fixture.engine.fail_key("1", KeyFault::Retryable, 100);
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    run_until(&relay, 10, |report| report.dead_lettered == 1).await;
    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, 10)
        .await
        .unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0].attempts, settings().max_attempts);
    assert!(
        letters[0].reason.starts_with("gave up after 3 attempts"),
        "{}",
        letters[0].reason
    );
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

/// 引擎整体不可达不消耗尝试次数：不可达次数超过 `max_attempts` 后变更仍然送达。
pub async fn unavailable_engine_does_not_consume_attempts(fixture: &Fixture) {
    fixture.engine.fail_batches(BatchFault::Unavailable, 5);
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    run_until(&relay, 20, |report| report.applied == 1).await;
    assert_eq!(fixture.keys().await, ["1"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}

/// 单个文档超过引擎单批字节上限永远无法提交：该行直接进 dead letter，不消耗重试，同批其他行照常送达。
pub async fn an_oversized_document_goes_to_dead_letter(fixture: &Fixture) {
    fixture.engine.limit_batch_bytes(100);
    fixture.insert(1, "small").await;
    fixture.insert(2, &"x".repeat(120)).await;
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!((report.applied, report.dead_lettered), (1, 1));

    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, 10)
        .await
        .unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0].key, "2");
    assert_eq!(letters[0].attempts, 1);
    assert!(
        letters[0].reason.contains("exceeds the engine batch limit"),
        "{}",
        letters[0].reason
    );
    assert_eq!(fixture.keys().await, ["1"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 1));
}

pub async fn batches_follow_engine_limits(fixture: &Fixture) {
    fixture.engine.limit_batch_docs(2);
    for id in 1..=5 {
        fixture.insert(id, "item").await;
    }
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!(report.applied, 5);
    assert_eq!(fixture.engine.batch_sizes(), [2, 2, 1]);
    assert_eq!(fixture.keys().await, ["1", "2", "3", "4", "5"]);
}
