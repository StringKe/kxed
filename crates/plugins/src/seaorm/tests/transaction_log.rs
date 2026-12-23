#![cfg(any(feature = "seaorm-sqlite", feature = "seaorm-mysql"))]

use super::log::{Entry, Logs};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};
use tracing::Level;

const COMMIT: &str = "database transaction commit failed";

async fn connect(url: String) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url);
    options.max_connections(1).sqlx_logging(false);
    Database::connect(options).await.unwrap()
}

fn levels(entries: &[Entry]) -> Vec<Level> {
    entries.iter().map(|(level, _)| *level).collect()
}

/// 字段里不能出现语句、表名、参数与连接串。
fn assert_redacted(entries: &[Entry], secrets: &[&str]) {
    for value in entries.iter().flat_map(|(_, fields)| fields.values()) {
        assert!(
            secrets.iter().all(|secret| !value.contains(secret)),
            "{value}"
        );
    }
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite {
    use super::*;
    use crate::seaorm::{begin_transaction, transaction, transaction_for};
    use sea_orm::{
        DatabaseTransaction, SqliteTransactionMode, TransactionOptions, TransactionTrait,
    };
    use std::time::Duration;

    const BEGIN: &str = "database transaction begin failed";

    /// 两个单连接池指向同一个库文件，拿不到锁立即返回 `SQLITE_BUSY`。
    async fn pair(root: &tempfile::TempDir) -> (DatabaseConnection, DatabaseConnection) {
        let url = format!("sqlite:{}?mode=rwc", root.path().join("locks.db").display());
        let (first, second) = (connect(url.clone()).await, connect(url).await);
        for db in [&first, &second] {
            db.execute_unprepared("PRAGMA busy_timeout = 0")
                .await
                .unwrap();
        }
        first
            .execute_unprepared("CREATE TABLE ledger (amount INTEGER)")
            .await
            .unwrap();
        (first, second)
    }

    /// 读事务持有共享锁，另一条连接能开始写事务但提交不了。
    async fn reader(db: &DatabaseConnection) -> DatabaseTransaction {
        let txn = db.begin().await.unwrap();
        txn.execute_unprepared("SELECT amount FROM ledger")
            .await
            .unwrap();
        txn
    }

    async fn insert(txn: std::sync::Arc<DatabaseTransaction>) -> Result<(), kxed_core::AppErr> {
        txn.execute_unprepared("INSERT INTO ledger VALUES (424242)")
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn exhausted_commit_conflicts_warn_with_the_database_code() {
        let logs = Logs::default();
        let _guard = tracing::subscriber::set_default(logs.clone());
        kxed_core::testing::pin_callsite_interest();
        let root = tempfile::tempdir().unwrap();
        let (writer, other) = pair(&root).await;
        let holder = reader(&other).await;

        let error = transaction(&writer, 2, insert).await.unwrap_err();

        assert_eq!(error.code(), Some("database_busy"));
        let entries = logs.matching(COMMIT);
        assert_eq!(levels(&entries), [Level::DEBUG, Level::WARN]);
        assert!(entries.iter().all(|(_, fields)| fields["code"] == "5"));
        assert_redacted(&entries, &["ledger", "424242", "locks.db"]);
        holder.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn timed_transactions_warn_when_commit_fails() {
        let logs = Logs::default();
        let _guard = tracing::subscriber::set_default(logs.clone());
        kxed_core::testing::pin_callsite_interest();
        let root = tempfile::tempdir().unwrap();
        let (writer, other) = pair(&root).await;
        let holder = reader(&other).await;

        transaction_for(&writer, Duration::from_secs(10), insert)
            .await
            .unwrap_err();

        let entries = logs.matching(COMMIT);
        assert_eq!(levels(&entries), [Level::WARN]);
        assert_eq!(entries[0].1["code"], "5");
        holder.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn begin_failures_warn_with_the_database_code() {
        let logs = Logs::default();
        let _guard = tracing::subscriber::set_default(logs.clone());
        kxed_core::testing::pin_callsite_interest();
        let root = tempfile::tempdir().unwrap();
        let (writer, other) = pair(&root).await;
        let holder = other
            .begin_with_options(TransactionOptions {
                sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                ..TransactionOptions::default()
            })
            .await
            .unwrap();

        transaction(&writer, 1, insert).await.unwrap_err();
        begin_transaction(&writer).await.unwrap_err();

        let entries = logs.matching(BEGIN);
        assert_eq!(levels(&entries), [Level::WARN, Level::WARN]);
        assert!(entries.iter().all(|(_, fields)| fields["code"] == "5"));
        holder.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn constraint_violations_at_commit_do_not_warn() {
        let logs = Logs::default();
        let _guard = tracing::subscriber::set_default(logs.clone());
        kxed_core::testing::pin_callsite_interest();
        let root = tempfile::tempdir().unwrap();
        let (db, _) = pair(&root).await;
        for sql in [
            "PRAGMA foreign_keys = ON",
            "CREATE TABLE parent (id INTEGER PRIMARY KEY)",
            "CREATE TABLE child (parent INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED)",
        ] {
            db.execute_unprepared(sql).await.unwrap();
        }

        let error = transaction(&db, 3, |txn| async move {
            txn.execute_unprepared("INSERT INTO child VALUES (7)")
                .await?;
            Ok(())
        })
        .await
        .unwrap_err();

        assert_eq!(error.code(), Some("database_foreign_key_violation"));
        assert_eq!(levels(&logs.matching(COMMIT)), [Level::DEBUG]);
    }
}

#[cfg(feature = "seaorm-mysql")]
mod tidb {
    use super::*;
    use crate::seaorm::transaction;

    /// 乐观事务提交时撞唯一索引得到 9007；二进制索引值让报文不是 UTF-8，驱动只给出解码失败。
    #[tokio::test]
    #[ignore = "需要本机 TiDB（默认 mysql://root@127.0.0.1:4000，可通过 KXED_TEST_TIDB_URL 覆盖）"]
    async fn commit_conflicts_log_the_error_number_or_the_decode_failure() {
        let logs = Logs::default();
        let _guard = tracing::subscriber::set_default(logs.clone());
        kxed_core::testing::pin_callsite_interest();
        let base = std::env::var("KXED_TEST_TIDB_URL")
            .unwrap_or_else(|_| String::from("mysql://root@127.0.0.1:4000"));
        let base = base.trim_end_matches('/');
        let name = format!("test_kxed_txn_log_{}", std::process::id());
        let admin = connect(base.to_owned()).await;
        admin
            .execute_unprepared(&format!("CREATE DATABASE {name}"))
            .await
            .unwrap();

        let outcome = tokio::spawn(conflicts(format!("{base}/{name}")));
        let outcome = outcome.await;
        admin
            .execute_unprepared(&format!("DROP DATABASE {name}"))
            .await
            .unwrap();
        outcome.unwrap();

        let entries = logs.matching(COMMIT);
        assert_eq!(levels(&entries), [Level::WARN, Level::WARN]);
        assert_eq!(entries[0].1["number"], "9007");
        assert_eq!(entries[0].1["code"], "HY000");
        assert_eq!(entries[1].1["kind"], "protocol");
        assert!(entries[1].1["error"].contains("utf-8 sequence"));
        assert_redacted(&entries, &["plain_keys", "binary_keys", "Write conflict"]);
    }

    /// `set_default` 只覆盖当前线程，单线程运行时里派生的任务仍写进同一份日志。
    async fn conflicts(url: String) {
        let (writer, other) = (connect(url.clone()).await, connect(url).await);
        writer
            .execute_unprepared("SET SESSION tidb_txn_mode = 'optimistic'")
            .await
            .unwrap();
        for (table, column, value) in [
            ("plain_keys", "VARCHAR(8) COLLATE utf8mb4_bin", "'same'"),
            ("binary_keys", "VARBINARY(8)", "x'80FF01'"),
        ] {
            other
                .execute_unprepared(&format!(
                    "CREATE TABLE {table} (id INT PRIMARY KEY, k {column} NOT NULL, UNIQUE KEY (k))"
                ))
                .await
                .unwrap();
            transaction(&writer, 1, |txn| {
                let other = other.clone();
                async move {
                    txn.execute_unprepared(&format!("INSERT INTO {table} VALUES (1, {value})"))
                        .await?;
                    other
                        .execute_unprepared(&format!("INSERT INTO {table} VALUES (2, {value})"))
                        .await?;
                    Ok(())
                }
            })
            .await
            .unwrap_err();
        }
    }
}
