//! `search dead retry` 的续接合同：跨批、截断后续接、中途存储错误保留已重放条数、只处理调用开始时已有的死信。

use crate::sync::support::{
    drop_outbox_trigger, install_outbox_trigger, Fixture, Item, OutboxFault,
};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed_plugins::search::sync::{DEAD_LETTER_TABLE, MAX_REPLAY_ROWS, OUTBOX_TABLE};
use kxed_plugins::search::Searchable;

/// 与 `dead_letter.rs` 的 `REPLAY_CHUNK` 相同：一次重放按这个条数分批提交。
const REPLAY_CHUNK: u64 = 500;
const SPANNING: u64 = 2 * REPLAY_CHUNK + 1;

/// 直接写入 key 为 `1..=count` 的死信，id 与 key 同序；relay 写死信要逐条失败，跨批的量走那条路太慢。
async fn seed_dead_letters(fixture: &Fixture, count: u64) {
    let backend = fixture.db.get_database_backend();
    let keys: Vec<u64> = (1..=count).collect();
    for chunk in keys.chunks(100) {
        let rows: Vec<String> = chunk
            .iter()
            .map(|key| format!("({key}, '{}', '{key}', {key}, 'seeded', 1, 0)", Item::INDEX))
            .collect();
        let sql = format!(
            "INSERT INTO {DEAD_LETTER_TABLE} (id, index_name, item_key, seq, reason, attempts, failed_at) VALUES {}",
            rows.join(", ")
        );
        let statement = Statement::from_string(backend, sql);
        fixture.db.execute_raw(statement).await.unwrap();
    }
}

/// outbox 的行数与不同 key 数：两者相等说明没有 key 被重放两次。
async fn outbox_rows(fixture: &Fixture) -> (i64, i64) {
    let backend = fixture.db.get_database_backend();
    let sql = format!("SELECT COUNT(*), COUNT(DISTINCT item_key) FROM {OUTBOX_TABLE}");
    let statement = Statement::from_string(backend, sql);
    let row = fixture.db.query_one_raw(statement).await.unwrap().unwrap();
    (
        row.try_get_by_index::<i64>(0).unwrap(),
        row.try_get_by_index::<i64>(1).unwrap(),
    )
}

async fn dead_letter_keys(fixture: &Fixture) -> Vec<String> {
    let letters = fixture
        .search
        .dead_letters(Item::INDEX, None, MAX_REPLAY_ROWS)
        .await
        .unwrap();
    letters.into_iter().map(|letter| letter.key).collect()
}

/// `max_rows` 小于死信数时跨两批后停下并给出 `next`；把 `next` 传回 `after` 续接，其余全部重放且没有重复。
pub async fn a_truncated_replay_resumes_from_next(fixture: &Fixture) {
    seed_dead_letters(fixture, SPANNING).await;
    let first = fixture
        .search
        .replay_dead_letters(Item::INDEX, None, REPLAY_CHUNK + 100)
        .await;
    assert_eq!(
        (first.replayed, first.interrupted),
        (REPLAY_CHUNK + 100, None)
    );
    assert!(first.next.is_some(), "rows remain after the bound");

    let rest = fixture
        .search
        .replay_dead_letters(Item::INDEX, first.next, MAX_REPLAY_ROWS)
        .await;
    assert_eq!(
        (rest.replayed, rest.next, rest.interrupted),
        (SPANNING - REPLAY_CHUNK - 100, None, None)
    );
    assert!(dead_letter_keys(fixture).await.is_empty());
    let spanning = i64::try_from(SPANNING).unwrap();
    assert_eq!(outbox_rows(fixture).await, (spanning, spanning));
}

/// 第二批的 outbox 写入在库里失败：第一批已提交并计数，`next` 为空；故障消除后同样的参数续接到完成。
pub async fn a_replay_interrupted_by_a_storage_error_resumes(fixture: &Fixture) {
    seed_dead_letters(fixture, SPANNING).await;
    let in_second_batch = (REPLAY_CHUNK + 100).to_string();
    install_outbox_trigger(
        &fixture.db,
        OutboxFault::Reject {
            on: &in_second_batch,
        },
    )
    .await;
    let interrupted = fixture
        .search
        .replay_dead_letters(Item::INDEX, None, MAX_REPLAY_ROWS)
        .await;
    assert_eq!(
        (interrupted.replayed, interrupted.next),
        (REPLAY_CHUNK, None)
    );
    assert!(
        interrupted.interrupted.is_some(),
        "the failed batch is reported"
    );
    let left = dead_letter_keys(fixture).await.len() as u64;
    assert_eq!(left, SPANNING - REPLAY_CHUNK, "the failed batch stays dead");

    drop_outbox_trigger(&fixture.db).await;
    let resumed = fixture
        .search
        .replay_dead_letters(Item::INDEX, None, MAX_REPLAY_ROWS)
        .await;
    assert_eq!(
        (resumed.replayed, resumed.next, resumed.interrupted),
        (SPANNING - REPLAY_CHUNK, None, None)
    );
    assert!(dead_letter_keys(fixture).await.is_empty());
    let spanning = i64::try_from(SPANNING).unwrap();
    assert_eq!(outbox_rows(fixture).await, (spanning, spanning));
}

/// 重放第一批时库里新写入一条死信，它的 id 大于调用开始时的最新 id，第二批读到它也不重放，留给下一次调用。
pub async fn a_dead_letter_written_during_a_replay_waits_for_the_next_call(fixture: &Fixture) {
    seed_dead_letters(fixture, REPLAY_CHUNK + 1).await;
    install_outbox_trigger(
        &fixture.db,
        OutboxFault::Plant {
            on: "1",
            planted: "planted",
        },
    )
    .await;
    let replay = fixture
        .search
        .replay_dead_letters(Item::INDEX, None, MAX_REPLAY_ROWS)
        .await;
    drop_outbox_trigger(&fixture.db).await;
    assert_eq!(
        (replay.replayed, replay.next, replay.interrupted),
        (REPLAY_CHUNK + 1, None, None)
    );
    assert_eq!(dead_letter_keys(fixture).await, ["planted"]);

    let next = fixture
        .search
        .replay_dead_letters(Item::INDEX, None, MAX_REPLAY_ROWS)
        .await;
    assert_eq!(
        (next.replayed, next.next, next.interrupted),
        (1, None, None)
    );
    assert!(dead_letter_keys(fixture).await.is_empty());
}
