//! 两个事务按相反顺序更新同两行，真实库报死锁（PostgreSQL 40P01、MySQL 与 TiDB 1213）：
//! `ctx.transaction` 让被选中的一方回滚后整段重放，两行各被两个事务改一次。

use super::{scalar, server, unique_table};
use crate::AppCtxDatabase;
use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppCtx, AppErr};
use sea_orm::{ConnectionTrait, Database};
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::Barrier;

/// 第一次执行时两边都拿到第一行的锁后才去更新第二行，死锁必然成环；重放时不再会合，等对方提交即可。
async fn crossed(
    ctx: &AppCtx,
    table: &str,
    order: [i64; 2],
    barrier: &Barrier,
    runs: &AtomicU32,
) -> Result<(), AppErr> {
    let mut first = true;
    ctx.transaction(5, |txn| {
        runs.fetch_add(1, Ordering::SeqCst);
        let wait = std::mem::take(&mut first);
        let [lead, follow] =
            order.map(|id| format!("UPDATE {table} SET n = n + 1 WHERE id = {id}"));
        async move {
            txn.execute_unprepared(&lead).await?;
            if wait {
                barrier.wait().await;
            }
            txn.execute_unprepared(&follow).await?;
            Ok(())
        }
    })
    .await
}

#[tokio::test]
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_real_deadlock_is_replayed_and_both_transactions_commit_once() {
    let db = Database::connect(server()).await.unwrap();
    let table = unique_table("kxed_replay");
    let create =
        format!("CREATE TABLE {table} (id BIGINT NOT NULL PRIMARY KEY, n BIGINT NOT NULL)");
    db.execute_unprepared(&create).await.unwrap();
    let seed = format!("INSERT INTO {table} (id, n) VALUES (1, 0), (2, 0)");
    db.execute_unprepared(&seed).await.unwrap();
    let ctx = AppCtx::new(AppState::with_framework_state(db.clone()).unwrap());
    let (barrier, runs) = (Barrier::new(2), AtomicU32::new(0));

    let both = async {
        tokio::join!(
            crossed(&ctx, &table, [1, 2], &barrier, &runs),
            crossed(&ctx, &table, [2, 1], &barrier, &runs),
        )
    };
    let (left, right) = tokio::time::timeout(EVENT_LIMIT, both)
        .await
        .expect("the database never resolved the deadlock");
    left.unwrap();
    right.unwrap();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        3,
        "exactly the deadlock victim replays"
    );
    for id in [1, 2] {
        let value = scalar(&db, format!("SELECT n FROM {table} WHERE id = {id}")).await;
        assert_eq!(value, 2, "row {id} is updated once by each transaction");
    }
    db.execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
    db.close().await.unwrap();
}
