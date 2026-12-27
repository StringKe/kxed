use super::{
    ConnectionLocality, connection_locality, is_connection_process_local, is_sqlite_memory,
};

#[test]
fn memory_urls_follow_the_sqlx_parser() {
    let sqlite = cfg!(feature = "seaorm-sqlite");
    for url in [
        "sqlite:",
        "sqlite::memory:",
        "sqlite://:memory:",
        "sqlite://?mode=memory",
        "sqlite:app?cache=shared&mode=memory",
        "sqlite:%3Amemory%3A",
        "sqlite://%3Amemory%3A",
        "sqlite:mem?mode=memory&cache=private",
    ] {
        assert_eq!(is_sqlite_memory(url), sqlite, "{url}");
    }
    for url in [
        "sqlite:app.db?mode=rwc",
        "sqlite://memory.db",
        "postgres://localhost/:memory:",
        "mysql://root@127.0.0.1:3306/app",
    ] {
        assert!(!is_sqlite_memory(url), "{url}");
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let absent = dir.path().join("absent.db");
    let absent_url = format!("sqlite://{}?mode=rwc", absent.display());
    assert!(!is_sqlite_memory(&absent_url));
    assert!(
        !absent.exists(),
        "probing an absent sqlite file URL must not create it"
    );
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn connection_locality_detects_in_memory_sqlite_variants_and_allows_file_sqlite() {
    use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};

    for url in [
        "sqlite::memory:",
        "sqlite::memory:?cache=shared",
        "sqlite://?mode=memory",
        "sqlite:k006_unit?cache=shared&mode=memory",
        "sqlite:file:k006_named?mode=memory&cache=shared",
        "sqlite:%3Amemory%3A",
        "sqlite://%3Amemory%3A",
        "sqlite:mem?mode=memory&cache=private",
    ] {
        let mut opts = ConnectOptions::new(url);
        opts.max_connections(1).min_connections(1);
        let db = Database::connect(opts).await.expect(url);
        let row = db
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "PRAGMA database_list",
            ))
            .await
            .expect("pragma")
            .expect("main row");
        let file: String = row.try_get("", "file").expect("file");
        assert!(file.is_empty(), "expected empty file for {url}");
        assert_eq!(
            connection_locality(&db),
            ConnectionLocality::ProcessLocal,
            "expected in-memory sqlite connection to be process-local: {url}"
        );
        // 连续探测后单连接池仍可正常执行查询（无连接泄露）
        assert!(is_connection_process_local(&db));
        db.query_one_raw(Statement::from_string(DbBackend::Sqlite, "SELECT 1"))
            .await
            .expect("pool usable after probe");
        db.close().await.expect("close");
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("shared.db").display()
    );
    let mut opts = ConnectOptions::new(file_url.clone());
    opts.max_connections(1).min_connections(1);
    let file_db = Database::connect(opts).await.expect("connect file sqlite");
    assert_eq!(
        connection_locality(&file_db),
        ConnectionLocality::Shared,
        "file-backed sqlite connection must not be treated as process-local: {file_url}"
    );
    assert!(!is_connection_process_local(&file_db));
    file_db.close().await.expect("close");
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_pool_detects_plain_memory_immediately_and_marks_encoded_indeterminate() {
    use sea_orm::{ConnectOptions, Database, TransactionTrait};
    use std::time::Instant;

    const OPTIONS_FAST_PATH_BUDGET: std::time::Duration = std::time::Duration::from_millis(500);

    // 1) 普通内存库：即使唯一连接被事务占满，也能由连接选项立即识别为 ProcessLocal。
    let mut plain_opts = ConnectOptions::new("sqlite::memory:");
    plain_opts.max_connections(1).min_connections(1);
    let plain_db = Database::connect(plain_opts).await.expect("plain");
    let tx = plain_db.begin().await.expect("hold plain tx");
    let started = Instant::now();
    assert_eq!(
        connection_locality(&plain_db),
        ConnectionLocality::ProcessLocal
    );
    assert!(
        started.elapsed() < OPTIONS_FAST_PATH_BUDGET,
        "plain memory URL should be detected from connect options without waiting for pool"
    );
    tx.rollback().await.expect("rollback plain");
    plain_db.close().await.expect("close plain");

    // 2) 编码内存库：连接选项看不出，唯一连接被占满时探测超时必须返回 Indeterminate（不放行）。
    let mut enc_opts = ConnectOptions::new("sqlite:%3Amemory%3A");
    enc_opts.max_connections(1).min_connections(1);
    let enc_db = Database::connect(enc_opts).await.expect("encoded");
    let tx = enc_db.begin().await.expect("hold encoded tx");
    let locality = connection_locality(&enc_db);
    assert!(
        matches!(locality, ConnectionLocality::Indeterminate(_)),
        "expected Indeterminate when pool is exhausted, got {locality:?}"
    );
    assert!(is_connection_process_local(&enc_db));
    tx.rollback().await.expect("rollback encoded");

    // 释放后正常查出 ProcessLocal
    assert_eq!(
        connection_locality(&enc_db),
        ConnectionLocality::ProcessLocal
    );
    enc_db.close().await.expect("close encoded");
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn closed_sqlite_pool_is_indeterminate_not_shared() {
    use sea_orm::{ConnectOptions, Database};

    let dir = tempfile::tempdir().expect("tempdir");
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("closed.db").display()
    );
    let mut opts = ConnectOptions::new(file_url);
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.expect("connect");
    db.close_by_ref().await.expect("close pool");
    let locality = connection_locality(&db);
    assert!(
        matches!(locality, ConnectionLocality::Indeterminate(_)),
        "closed sqlite pool must fail closed as Indeterminate, got {locality:?}"
    );
}

#[cfg(feature = "seaorm-mysql")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mysql_connection_is_always_shared_even_when_sole_connection_is_busy() {
    use super::super::fake_mysql_server::FakeMysqlServer;
    use super::super::mysql_release::MysqlReleaseState;
    use sea_orm::{SqlxMySqlConnector, TransactionTrait};
    use std::sync::Arc;

    let server = FakeMysqlServer::start("8.0.39").await;
    let pool = server
        .connect_pool(Arc::new(MysqlReleaseState::new()), false, false)
        .await;
    let db = SqlxMySqlConnector::from_sqlx_mysql_pool(pool);
    assert_eq!(connection_locality(&db), ConnectionLocality::Shared);
    let tx = db.begin().await.expect("begin on fake mysql");
    assert_eq!(
        connection_locality(&db),
        ConnectionLocality::Shared,
        "shared MySQL pool must remain Shared even when sole connection is occupied"
    );
    assert!(!is_connection_process_local(&db));
    let _ = tx.rollback().await;
    let _ = db.close().await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn supplied_database_reprobes_indeterminate_after_release_and_never_allows_memory() {
    use super::SuppliedDatabaseProcessLocal;
    use sea_orm::{ConnectOptions, Database, TransactionTrait};

    // 1) 文件库：构造时与首次探测均被占满 -> Indeterminate；释放后重探 -> Shared 并缓存。
    let dir = tempfile::tempdir().expect("tempdir");
    let file_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("reprobe.db").display()
    );
    let mut file_opts = ConnectOptions::new(file_url);
    file_opts.max_connections(1).min_connections(1);
    let file_db = Database::connect(file_opts).await.expect("connect file");
    let held = file_db.begin().await.expect("hold sole file connection");
    let supplied_file = SuppliedDatabaseProcessLocal::new(file_db.clone());
    assert!(
        matches!(
            supplied_file.locality(),
            ConnectionLocality::Indeterminate(_)
        ),
        "busy file pool must fail closed as Indeterminate"
    );
    held.rollback().await.expect("release sole file connection");
    assert_eq!(
        supplied_file.locality(),
        ConnectionLocality::Shared,
        "released file pool must recover to Shared on re-probe"
    );
    // 已确认 Shared 后缓存生效，即使后续再次占满也不再回退到 Indeterminate。
    let held_again = file_db.begin().await.expect("re-hold file connection");
    assert_eq!(supplied_file.locality(), ConnectionLocality::Shared);
    held_again.rollback().await.expect("release again");
    file_db.close().await.expect("close file");

    // 2) 编码内存库：占满时返回 Indeterminate，释放后重探确认 ProcessLocal（始终拒绝）。
    let mut enc_opts = ConnectOptions::new("sqlite:%3Amemory%3A");
    enc_opts.max_connections(1).min_connections(1);
    let enc_db = Database::connect(enc_opts).await.expect("connect encoded");
    let enc_held = enc_db.begin().await.expect("hold encoded connection");
    let supplied_enc = SuppliedDatabaseProcessLocal::new(enc_db.clone());
    assert!(
        matches!(
            supplied_enc.locality(),
            ConnectionLocality::Indeterminate(_)
        ),
        "busy encoded memory pool must fail closed as Indeterminate"
    );
    enc_held
        .rollback()
        .await
        .expect("release encoded connection");
    assert_eq!(
        supplied_enc.locality(),
        ConnectionLocality::ProcessLocal,
        "released encoded memory pool must resolve to ProcessLocal"
    );
    enc_db.close().await.expect("close encoded");

    // 3) 普通内存库：即便占满也经连接选项快速确认 ProcessLocal。
    let mut plain_opts = ConnectOptions::new("sqlite::memory:");
    plain_opts.max_connections(1).min_connections(1);
    let plain_db = Database::connect(plain_opts).await.expect("connect plain");
    let plain_held = plain_db.begin().await.expect("hold plain connection");
    let supplied_plain = SuppliedDatabaseProcessLocal::new(plain_db.clone());
    assert_eq!(supplied_plain.locality(), ConnectionLocality::ProcessLocal);
    plain_held
        .rollback()
        .await
        .expect("release plain connection");
    plain_db.close().await.expect("close plain");

    // 4) 已关闭文件库池：持续返回 Indeterminate（不放行）。
    let closed_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("closed_supplied.db").display()
    );
    let mut closed_opts = ConnectOptions::new(closed_url);
    closed_opts.max_connections(1).min_connections(1);
    let closed_db = Database::connect(closed_opts)
        .await
        .expect("connect closed");
    closed_db.close_by_ref().await.expect("close pool");
    let supplied_closed = SuppliedDatabaseProcessLocal::new(closed_db);
    assert!(matches!(
        supplied_closed.locality(),
        ConnectionLocality::Indeterminate(_)
    ));
}
