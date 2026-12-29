use std::time::Duration;

use sea_orm::DbBackend;

use super::renewer::renew_interval_for;
use super::sql;
use super::{DEFAULT_WORKER_LEASE_TABLE, WorkerLeaseStore};

#[test]
fn validates_table_name_and_generates_backend_specific_db_clock_sql() {
    assert!(WorkerLeaseStore::new("custom_worker_leases").is_ok());
    assert!(WorkerLeaseStore::new("").is_err());
    assert!(WorkerLeaseStore::new("1invalid").is_err());
    assert!(WorkerLeaseStore::new("leases; DROP TABLE users").is_err());

    let pg = sql::takeover_expired_stmt(
        DbBackend::Postgres,
        DEFAULT_WORKER_LEASE_TABLE,
        "job:1",
        "node-a",
        5_000,
    )
    .unwrap();
    assert!(pg.sql.contains("clock_timestamp()"));
    assert!(pg.sql.contains("$1"));

    let mysql = sql::insert_fresh_stmt(
        DbBackend::MySql,
        DEFAULT_WORKER_LEASE_TABLE,
        "job:1",
        "node-a",
        5_000,
    )
    .unwrap();
    assert!(mysql.sql.contains("INSERT IGNORE INTO"));
    assert!(mysql.sql.contains("UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3))"));

    let sqlite = sql::insert_fresh_stmt(
        DbBackend::Sqlite,
        DEFAULT_WORKER_LEASE_TABLE,
        "job:1",
        "node-a",
        5_000,
    )
    .unwrap();
    assert!(sqlite.sql.contains("ON CONFLICT (lease_key) DO NOTHING"));
    assert!(sqlite.sql.contains("julianday('now')"));

    let pg_lock = sql::verify_owned_for_update_stmt(
        DbBackend::Postgres,
        DEFAULT_WORKER_LEASE_TABLE,
        "job:1",
        "node-a",
        7,
    )
    .unwrap();
    assert!(pg_lock.sql.contains("FOR UPDATE"));
    assert!(pg_lock.sql.contains("clock_timestamp()"));
    assert!(pg_lock.sql.contains("$3"));

    let mysql_lock = sql::verify_owned_for_update_stmt(
        DbBackend::MySql,
        DEFAULT_WORKER_LEASE_TABLE,
        "job:1",
        "node-a",
        7,
    )
    .unwrap();
    assert!(mysql_lock.sql.contains("FOR UPDATE"));
    assert!(
        mysql_lock
            .sql
            .contains("UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3))")
    );

    let sqlite_lock = sql::verify_owned_for_update_stmt(
        DbBackend::Sqlite,
        DEFAULT_WORKER_LEASE_TABLE,
        "job:1",
        "node-a",
        7,
    )
    .unwrap();
    assert!(!sqlite_lock.sql.contains("FOR UPDATE"));
    assert!(sqlite_lock.sql.contains("julianday('now')"));

    assert_eq!(
        renew_interval_for(Duration::from_secs(30)),
        Duration::from_secs(10)
    );
    assert_eq!(
        renew_interval_for(Duration::from_millis(60)),
        Duration::from_millis(20)
    );
    assert_eq!(
        renew_interval_for(Duration::from_millis(10)),
        Duration::from_millis(20)
    );
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite_runtime {
    use std::time::Duration;

    use sea_orm::{
        ConnectOptions, ConnectionTrait, Database, DatabaseConnection, TransactionTrait,
    };

    use super::super::{WorkerLease, WorkerLeaseStore};

    async fn mem_db() -> DatabaseConnection {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).min_connections(1);
        let db = Database::connect(options).await.unwrap();
        WorkerLease::ensure_table(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn acquire_mutex_renew_verify_release_and_anti_aba_fencing() {
        let db = mem_db().await;
        let ttl = Duration::from_millis(250);

        let lease_a = WorkerLease::acquire(&db, "sync:orders", "worker-a", ttl)
            .await
            .unwrap()
            .expect("worker-a acquires initial lease");
        assert_eq!(lease_a.fencing_token, 1);
        assert!(lease_a.expires_at_ms > lease_a.claimed_at_ms);

        // 有效期内 worker-b 与 worker-a 自己都不能重复抢占。
        assert!(
            WorkerLease::acquire(&db, "sync:orders", "worker-b", ttl)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            WorkerLease::acquire(&db, "sync:orders", "worker-a", ttl)
                .await
                .unwrap()
                .is_none()
        );

        // 事务内归属校验对当前持锁者通过。
        let txn = db.begin().await.unwrap();
        assert!(lease_a.verify_owned(&txn).await.unwrap());
        txn.commit().await.unwrap();

        // 续租延长 DB 时钟过期时间并保持 fencing_token 不变。
        tokio::time::sleep(Duration::from_millis(25)).await;
        let renewed_a = lease_a
            .renew(&db, Duration::from_millis(400))
            .await
            .unwrap()
            .expect("worker-a renews active lease");
        assert_eq!(renewed_a.fencing_token, lease_a.fencing_token);
        assert!(renewed_a.expires_at_ms > lease_a.expires_at_ms);

        // 正常释放后重复释放返回 false；同 owner 重新获取时 fencing_token 递增为 2（防 ABA）。
        assert!(renewed_a.release(&db).await.unwrap());
        assert!(!renewed_a.release(&db).await.unwrap());

        let lease_a2 = WorkerLease::acquire(&db, "sync:orders", "worker-a", ttl)
            .await
            .unwrap()
            .expect("worker-a reacquires after release");
        assert_eq!(lease_a2.fencing_token, 2);

        // 防 ABA：旧凭据 lease_a（同 owner_id 但 fencing_token = 1）的续租、核验、释放全部被拒绝！
        assert!(lease_a.renew(&db, ttl).await.unwrap().is_none());
        assert!(!lease_a.verify_owned(&db).await.unwrap());
        assert!(!lease_a.release(&db).await.unwrap());
        assert!(lease_a2.verify_owned(&db).await.unwrap());
    }

    #[tokio::test]
    async fn expired_lease_is_taken_over_by_db_clock_with_monotonic_fencing_token() {
        let db = mem_db().await;
        let store = WorkerLeaseStore::default();
        let short_ttl = Duration::from_millis(80);

        let lease_a = store
            .acquire(&db, "cron:settle", "node-1", short_ttl)
            .await
            .unwrap()
            .expect("node-1 acquires lease");
        assert_eq!(lease_a.fencing_token, 1);

        tokio::time::sleep(Duration::from_millis(120)).await;

        // 过期后旧凭据无法续租或通过校验。
        assert!(!store.verify_owned(&db, &lease_a).await.unwrap());
        assert!(
            store
                .renew(&db, &lease_a, short_ttl)
                .await
                .unwrap()
                .is_none()
        );

        // node-2 接管过期租约，fencing_token 严格递增为 2。
        let lease_b = store
            .acquire(&db, "cron:settle", "node-2", Duration::from_secs(5))
            .await
            .unwrap()
            .expect("node-2 takes over expired lease");
        assert_eq!(lease_b.fencing_token, 2);
        assert_eq!(lease_b.owner_id, "node-2");
        assert!(store.verify_owned(&db, &lease_b).await.unwrap());

        // 旧持有者无法释放已被 node-2 接管的租约。
        assert!(!store.release(&db, &lease_a).await.unwrap());
        assert!(store.verify_owned(&db, &lease_b).await.unwrap());

        // 确认行保留而不是删行，且 db_now_ms 可用。
        let now = store.db_now_ms(&db).await.unwrap();
        assert!(now > 1_700_000_000_000);
        let row = db
            .query_one_raw(sea_orm::Statement::from_string(
                sea_orm::DbBackend::Sqlite,
                "SELECT COUNT(*) AS cnt FROM kxed_worker_leases WHERE lease_key = 'cron:settle'",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get::<i64>("", "cnt").unwrap(), 1);
    }

    #[tokio::test]
    async fn custom_table_store_isolates_leases_and_rejects_empty_inputs() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).min_connections(1);
        let db = Database::connect(options).await.unwrap();

        let store = WorkerLeaseStore::new("custom_job_leases").unwrap();
        store.ensure_table(&db).await.unwrap();

        assert!(
            store
                .acquire(&db, "   ", "node-1", Duration::from_secs(1))
                .await
                .is_err()
        );
        assert!(
            store
                .acquire(&db, "job:1", "", Duration::from_secs(1))
                .await
                .is_err()
        );

        let lease = store
            .acquire(&db, "job:1", "node-1", Duration::from_secs(5))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(lease.fencing_token, 1);
        assert!(store.verify_owned(&db, &lease).await.unwrap());
    }

    #[tokio::test]
    async fn verify_owned_for_update_checks_owned_expired_and_stolen_in_tx() {
        let db = mem_db().await;
        let ttl = Duration::from_millis(90);

        let lease_a = WorkerLease::acquire(&db, "tx:fence", "worker-a", ttl)
            .await
            .unwrap()
            .expect("worker-a acquires lease");

        let txn = db.begin().await.unwrap();
        assert!(lease_a.verify_owned_for_update(&txn).await.unwrap());
        txn.commit().await.unwrap();

        tokio::time::sleep(Duration::from_millis(120)).await;

        let txn = db.begin().await.unwrap();
        assert!(!lease_a.verify_owned_for_update(&txn).await.unwrap());
        txn.commit().await.unwrap();

        let lease_b = WorkerLease::acquire(&db, "tx:fence", "worker-b", Duration::from_secs(5))
            .await
            .unwrap()
            .expect("worker-b steals expired lease");
        assert_eq!(lease_b.fencing_token, 2);

        let txn = db.begin().await.unwrap();
        assert!(!lease_a.verify_owned_for_update(&txn).await.unwrap());
        assert!(lease_b.verify_owned_for_update(&txn).await.unwrap());
        txn.commit().await.unwrap();
    }

    #[tokio::test]
    async fn lease_renewer_renews_while_active_and_stops_on_stop_and_drop() {
        let db = mem_db().await;
        let ttl = Duration::from_millis(120);

        let lease = WorkerLease::acquire(&db, "bg:renew", "worker-a", ttl)
            .await
            .unwrap()
            .expect("worker-a acquires lease");
        let renewer = lease.spawn_renewer(db.clone(), ttl);

        // 超过 2 倍 TTL 后仍由后台续租保活。
        tokio::time::sleep(Duration::from_millis(260)).await;
        assert!(renewer.is_owned());
        assert!(!renewer.is_lost());
        assert!(lease.verify_owned(&db).await.unwrap());

        // 显式 stop 后不再续租，等待超过 TTL 后自然过期。
        renewer.stop().await;
        tokio::time::sleep(Duration::from_millis(160)).await;
        assert!(!lease.verify_owned(&db).await.unwrap());

        // Drop 同样立即中止后台续租任务。
        let lease2 = WorkerLease::acquire(&db, "bg:renew", "worker-a", ttl)
            .await
            .unwrap()
            .expect("worker-a reacquires lease");
        let renewer2 = lease2.spawn_renewer(db.clone(), ttl);
        drop(renewer2);
        tokio::time::sleep(Duration::from_millis(160)).await;
        assert!(!lease2.verify_owned(&db).await.unwrap());
    }

    #[tokio::test]
    async fn lease_renewer_marks_lost_on_release_and_consecutive_errors() {
        let db = mem_db().await;
        let ttl = Duration::from_millis(90);

        let lease = WorkerLease::acquire(&db, "bg:lost", "worker-a", ttl)
            .await
            .unwrap()
            .expect("worker-a acquires lease");
        let renewer = lease.spawn_renewer(db.clone(), ttl);

        assert!(lease.release(&db).await.unwrap());
        let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
        while renewer.is_owned() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(renewer.is_lost());
        renewer.stop().await;

        // 连续数据库错误达上限时同样标记失租。
        let err_store = WorkerLeaseStore::new("ephemeral_leases").unwrap();
        err_store.ensure_table(&db).await.unwrap();
        let lease_err = err_store
            .acquire(&db, "bg:err", "worker-a", ttl)
            .await
            .unwrap()
            .expect("acquire on ephemeral table");
        let renewer_err = err_store.spawn_renewer(db.clone(), lease_err, ttl);

        db.execute_raw(sea_orm::Statement::from_string(
            sea_orm::DbBackend::Sqlite,
            "DROP TABLE ephemeral_leases",
        ))
        .await
        .unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while renewer_err.is_owned() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(renewer_err.is_lost());
        renewer_err.stop().await;
    }
}
