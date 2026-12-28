//! 真实 TiDB/MySQL 上验证多键跨 Region 悲观写被取消后的回报：
//! TiDB 不回报 `Confirmed`，必须隔离并确认会话退出；非 TiDB MySQL 回报 `Confirmed`。
//! 需 `KXED_TEST_SEAORM_DATABASE_URL` 指向隔离测试库（例如本机 `mysql://root:@127.0.0.1:4000/<db>`）。

use super::tx_cancel::{TX_BUDGET, is_tidb, session_is_alive};
use super::{config, scalar, server_with, session, unique_table};
use crate::seaorm::tests::metrics_support::Counters;
use crate::seaorm::{
    CancellableTransaction, RollbackConfirmation, TransactionTimeoutOptions, transaction_for,
};
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::sqlx::{self, Connection, MySqlConnection};
use sea_orm::{ConnectionTrait, DbBackend, IsolationLevel, Statement, TransactionOptions};
use std::time::Duration;

const LOCK_WAIT_ERROR: u16 = 3572;
const SCOPE_KEY: &str = "test-room";
const NS: &str = "test-snapshot-scope";
const STAMP: &str = "2026-12-18 00:00:00.000001";

struct Tables {
    scopes: String,
    snapshots: String,
}

impl Tables {
    fn new(prefix: &str) -> Self {
        let base = unique_table(prefix);
        Self {
            scopes: format!("{base}_scopes"),
            snapshots: format!("{base}_snapshots"),
        }
    }

    async fn setup(&self, conn: &mut MySqlConnection, split_regions: bool) {
        let scopes = format!(
            "CREATE TABLE {} (id BIGINT NOT NULL PRIMARY KEY, scope_key VARCHAR(150) NOT NULL, \
             revision BIGINT NOT NULL, UNIQUE KEY uk_scope_key(scope_key)) \
             CHARACTER SET utf8mb4 COLLATE utf8mb4_bin",
            self.scopes
        );
        let seed_scope = format!("INSERT INTO {} VALUES (1, '{SCOPE_KEY}', 1)", self.scopes);
        let snapshots = format!(
            "CREATE TABLE {} (id BIGINT NOT NULL PRIMARY KEY, scope_key VARCHAR(150) NOT NULL, \
             kind VARCHAR(40) NOT NULL, object_ref VARCHAR(180) NOT NULL, revision BIGINT NOT NULL, \
             state_json LONGTEXT NOT NULL, created_at DATETIME(6) NOT NULL, updated_at DATETIME(6) NOT NULL, \
             UNIQUE KEY uk_game_object(scope_key, kind, object_ref)) \
             CHARACTER SET utf8mb4 COLLATE utf8mb4_bin",
            self.snapshots
        );
        let add_col = format!(
            "ALTER TABLE {} ADD COLUMN test_actor VARCHAR(180) GENERATED ALWAYS AS \
             (CASE WHEN kind='rtp_restriction' AND LEFT(object_ref, 7)='player:' THEN object_ref ELSE NULL END) VIRTUAL",
            self.snapshots
        );
        let add_idx = format!(
            "CREATE UNIQUE INDEX test_actor_delay ON {}(test_actor)",
            self.snapshots
        );
        for ddl in [scopes, seed_scope, snapshots, add_col, add_idx] {
            sqlx::query(sqlx::AssertSqlSafe(ddl))
                .execute(&mut *conn)
                .await
                .unwrap();
        }
        if split_regions {
            // 将第二唯一索引切分到独立 TiKV Region，确定性复现跨 Region 并发悲观加锁。
            let split = format!(
                "SPLIT TABLE {} INDEX test_actor_delay BETWEEN ('a') AND ('z') REGIONS 2",
                self.snapshots
            );
            sqlx::query(sqlx::AssertSqlSafe(split))
                .execute(&mut *conn)
                .await
                .unwrap();
        }
    }

    async fn drop_all(&self, conn: &mut MySqlConnection) {
        for table in [&self.snapshots, &self.scopes] {
            let sql = format!("DROP TABLE IF EXISTS {table}");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&mut *conn)
                .await
                .unwrap();
        }
    }
}

async fn probe_nowait(conn: &mut MySqlConnection, sql: String) -> bool {
    let mut tx = conn.begin().await.unwrap();
    let res = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
        .fetch_optional(&mut *tx)
        .await;
    tx.rollback().await.unwrap();
    match res {
        Ok(_) => true,
        Err(sqlx::Error::Database(e))
            if e.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
                .is_some_and(|e| e.number() == LOCK_WAIT_ERROR) =>
        {
            false
        }
        other => panic!("unexpected NOWAIT probe outcome: {other:?}"),
    }
}

fn scope_probe_sql(tables: &Tables) -> String {
    format!(
        "SELECT id FROM {} WHERE id = 1 FOR UPDATE NOWAIT",
        tables.scopes
    )
}

fn business_uk_probe_sql(tables: &Tables, actor: &str) -> String {
    format!(
        "SELECT id FROM {} USE INDEX (uk_game_object) \
         WHERE scope_key = '{NS}' AND kind = 'rtp_restriction' AND object_ref = '{actor}' FOR UPDATE NOWAIT",
        tables.snapshots
    )
}

fn aux_uk_probe_sql(tables: &Tables, actor: &str) -> String {
    format!(
        "SELECT id FROM {} USE INDEX (test_actor_delay) WHERE test_actor = '{actor}' FOR UPDATE NOWAIT",
        tables.snapshots
    )
}

fn build_insert_stmt(tables: &Tables, id: i64, actor: &str, use_select_guard: bool) -> Statement {
    if use_select_guard {
        let sql = format!(
            "INSERT INTO {}(id, scope_key, kind, object_ref, revision, state_json, created_at, updated_at) \
             SELECT ?, ?, 'rtp_restriction', ?, ?, ?, ?, ? FROM dual \
             WHERE NOT EXISTS (SELECT id FROM {} WHERE scope_key = ? AND kind = 'rtp_restriction' \
             AND object_ref = ? LIMIT 1 FOR UPDATE NOWAIT)",
            tables.snapshots, tables.snapshots
        );
        Statement::from_sql_and_values(
            DbBackend::MySql,
            sql,
            [
                id.into(),
                NS.into(),
                actor.into(),
                2_i64.into(),
                "{\"v\":2}".into(),
                STAMP.into(),
                STAMP.into(),
                NS.into(),
                actor.into(),
            ],
        )
    } else {
        let sql = format!(
            "INSERT INTO {}(id, scope_key, kind, object_ref, revision, state_json, created_at, updated_at) \
             VALUES (?, ?, 'rtp_restriction', ?, ?, ?, ?, ?)",
            tables.snapshots
        );
        Statement::from_sql_and_values(
            DbBackend::MySql,
            sql,
            [
                id.into(),
                NS.into(),
                actor.into(),
                2_i64.into(),
                "{\"v\":2}".into(),
                STAMP.into(),
                STAMP.into(),
            ],
        )
    }
}

/// 复现 gw-game 多键跨 Region 悲观写取消场景（覆盖 `INSERT ... SELECT` 与直接 `VALUES`）：
/// TiDB 下即使关闭 fair locking 仍可能遗留兄弟唯一键孤儿锁，因此不回报 `Confirmed`，
/// 必须释放前置范围锁、隔离连接、终止并确认服务端会话退出后返回 `Isolated { session_terminated: true }`。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_multikey_cross_region_never_confirms_and_terminates_session() {
    let url = server_with("mysql");
    let tables = Tables::new("kxed_tx_mk");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    let tidb = is_tidb(&mut observer).await;
    tables.setup(&mut observer, tidb).await;

    let counters = Counters::default();
    let _metrics_guard = metrics::set_default_local_recorder(&counters);
    let db = config(&url, false).connect().await.unwrap();
    let mut observed_tidb_sibling_residual = 0_usize;

    for (round, use_select_guard) in [(0_i64, true), (1, false), (2, true), (3, false)] {
        let actor = format!("player:multikey_case_{round}");
        let mut blocker = blocker_conn.begin().await.unwrap();
        let blocker_sql = format!(
            "INSERT INTO {}(id, scope_key, kind, object_ref, revision, state_json, created_at, updated_at) \
             VALUES ({}, 'test-wait-scope', 'rtp_restriction', '{actor}', 1, '{{}}', '{STAMP}', '{STAMP}')",
            tables.snapshots,
            -(round + 10)
        );
        sqlx::query(sqlx::AssertSqlSafe(blocker_sql))
            .execute(&mut *blocker)
            .await
            .unwrap();

        let writer_session = session(&db).await;
        let opts = TransactionOptions {
            isolation_level: Some(IsolationLevel::ReadCommitted),
            ..TransactionOptions::default()
        };
        let tx = CancellableTransaction::begin_with_options(&db, opts)
            .await
            .unwrap();
        assert!(tx.supports_cancel());
        assert_eq!(tx.can_confirm_after_cancel(), !tidb);

        let lock_scope = Statement::from_sql_and_values(
            DbBackend::MySql,
            format!(
                "SELECT revision FROM {} WHERE scope_key = ? FOR UPDATE",
                tables.scopes
            ),
            [SCOPE_KEY.into()],
        );
        assert!(tx.query_one_raw(lock_scope).await.unwrap().is_some());
        assert!(!probe_nowait(&mut observer, scope_probe_sql(&tables)).await);
        assert!(probe_nowait(&mut observer, business_uk_probe_sql(&tables, &actor)).await);
        assert!(!probe_nowait(&mut observer, aux_uk_probe_sql(&tables, &actor)).await);

        let insert = build_insert_stmt(&tables, round + 100, &actor, use_select_guard);
        let timed = tokio::time::timeout_at(
            tokio::time::Instant::now() + TX_BUDGET,
            tx.execute_raw(insert),
        )
        .await;
        assert!(
            timed.is_err(),
            "round {round}: multi-key INSERT must block until timeout"
        );

        let confirmation = tokio::time::timeout(EVENT_LIMIT, tx.cancel_and_rollback())
            .await
            .expect("rollback handle must settle within EVENT_LIMIT");

        assert!(
            probe_nowait(&mut observer, scope_probe_sql(&tables)).await,
            "round {round}: prior scope lock must be freed while blocker still holds aux unique key"
        );

        let business_free_before_blocker_rb =
            probe_nowait(&mut observer, business_uk_probe_sql(&tables, &actor)).await;
        blocker.rollback().await.unwrap();
        assert!(
            probe_nowait(&mut observer, aux_uk_probe_sql(&tables, &actor)).await,
            "round {round}: blocked aux unique key must be free immediately after blocker rolls back"
        );
        let business_free_after_blocker_rb =
            probe_nowait(&mut observer, business_uk_probe_sql(&tables, &actor)).await;

        if tidb {
            assert!(
                matches!(
                    confirmation,
                    RollbackConfirmation::Isolated {
                        session_terminated: true,
                        ..
                    }
                ),
                "round {round}: TiDB multi-key cancel must never return Confirmed, got {confirmation:?}"
            );
            assert!(confirmation.is_connection_discarded());
            assert!(
                !session_is_alive(&mut observer, writer_session).await,
                "round {round}: TiDB session {writer_session} must be gone before reporting Isolated"
            );
            if !business_free_before_blocker_rb && !business_free_after_blocker_rb {
                observed_tidb_sibling_residual += 1;
            }
            let next_session = session(&db).await;
            assert_ne!(next_session, writer_session);
            assert_eq!(
                scalar(
                    &db,
                    "SELECT CAST(@@SESSION.tidb_pessimistic_txn_fair_locking AS SIGNED)"
                )
                .await,
                1
            );
        } else {
            assert_eq!(confirmation, RollbackConfirmation::Confirmed);
            assert!(business_free_after_blocker_rb);
        }
    }

    if tidb {
        assert_eq!(
            observed_tidb_sibling_residual, 4,
            "cross-region split must deterministically reproduce TiDB sibling residual lock in all 4 rounds"
        );
        assert!(counters.value("kxed_database_release_close_total{reason=quarantined}") >= 4);
    }

    db.close().await.unwrap();
    tables.drop_all(&mut observer).await;
    blocker_conn.close().await.unwrap();
    observer.close().await.unwrap();
}

/// 对照验证：在同一跨 Region 多键表上改用事务局部 `with_lock_wait_timeout(1s)`（由 TiKV 自身报 1205，
/// 不发 `KILL TIDB QUERY` 取消上下文）时，`asyncPessimisticRollback` 正常完成，返回 `Confirmed` 且零残锁。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated TiDB/MySQL test database"]
async fn cancellable_tx_multikey_local_lock_wait_timeout_confirms_without_residual_lock() {
    let url = server_with("mysql");
    let tables = Tables::new("kxed_tx_mk_lwt");
    let mut blocker_conn = MySqlConnection::connect(&url).await.unwrap();
    let mut observer = MySqlConnection::connect(&url).await.unwrap();
    let tidb = is_tidb(&mut observer).await;
    tables.setup(&mut observer, tidb).await;

    let db = config(&url, false).connect().await.unwrap();
    let initial_session = session(&db).await;
    let actor = "player:multikey_lwt_case";

    let mut blocker = blocker_conn.begin().await.unwrap();
    let blocker_sql = format!(
        "INSERT INTO {}(id, scope_key, kind, object_ref, revision, state_json, created_at, updated_at) \
         VALUES (-20, 'test-wait-scope', 'rtp_restriction', '{actor}', 1, '{{}}', '{STAMP}', '{STAMP}')",
        tables.snapshots
    );
    sqlx::query(sqlx::AssertSqlSafe(blocker_sql))
        .execute(&mut *blocker)
        .await
        .unwrap();

    let scope_sql = format!(
        "SELECT revision FROM {} WHERE scope_key = ? FOR UPDATE",
        tables.scopes
    );
    let insert = build_insert_stmt(&tables, 200, actor, false);
    let options = TransactionTimeoutOptions::new(Duration::from_secs(5))
        .with_isolation_level(IsolationLevel::ReadCommitted)
        .with_lock_wait_timeout(Duration::from_secs(1));

    let err = transaction_for(&db, options, |txn| async move {
        let lock_scope =
            Statement::from_sql_and_values(DbBackend::MySql, scope_sql, [SCOPE_KEY.into()]);
        txn.query_one_raw(lock_scope).await?;
        txn.execute_raw(insert).await?;
        Ok::<(), kxed_core::AppErr>(())
    })
    .await
    .expect_err("multi-key INSERT with 1s local lock_wait_timeout must fail with 1205");

    assert!(!err.is_timed_out());
    assert_eq!(
        err.wait_rollback().await,
        Some(RollbackConfirmation::Confirmed),
        "non-killed 1205 rollback must return Confirmed"
    );
    assert!(probe_nowait(&mut observer, scope_probe_sql(&tables)).await);
    assert!(
        probe_nowait(&mut observer, business_uk_probe_sql(&tables, actor)).await,
        "without KILL canceling ctx, sibling unique key must be immediately free"
    );
    blocker.rollback().await.unwrap();
    assert!(probe_nowait(&mut observer, aux_uk_probe_sql(&tables, actor)).await);
    assert_eq!(session(&db).await, initial_session);

    db.close().await.unwrap();
    tables.drop_all(&mut observer).await;
    blocker_conn.close().await.unwrap();
    observer.close().await.unwrap();
}
