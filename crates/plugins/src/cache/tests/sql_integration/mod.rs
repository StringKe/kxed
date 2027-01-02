use crate::cache::{Cache, CacheLocality, CachePlugin, CacheScope};
use crate::seaorm::SeaOrmPlugin;
use kxed_core::testing::PluginHarness;

#[tokio::test]
async fn cache_plugin_boots_with_sql_and_database_backends() {
    let missing = PluginHarness::new()
        .config_override("cache.backend", "sql")
        .plugin(CachePlugin::new())
        .boot()
        .await
        .err()
        .expect("sql backend without SeaOrmPlugin must fail");
    assert!(missing.is_configuration(), "{missing}");

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("cache.sqlite");
    let file_url = format!("sqlite://{}?mode=rwc", db_path.display());

    let mut running = PluginHarness::new()
        .config_override("database.url", file_url)
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let scope = running.require_state::<CacheScope>().unwrap();
    assert_eq!(scope.locality(), CacheLocality::Shared);
    let cache = running.require_state::<Cache>().unwrap();
    cache.insert("plugin_key", &b"ok"[..]).await.unwrap();
    assert_eq!(
        cache.get("plugin_key").await.unwrap().as_deref(),
        Some(&b"ok"[..])
    );
    running.shutdown().await.unwrap();

    let mut mem = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "database")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(
        mem.require_state::<CacheScope>().unwrap().locality(),
        CacheLocality::ProcessLocal
    );
    mem.shutdown().await.unwrap();
}

#[cfg(feature = "auth-otp")]
#[tokio::test]
async fn otp_plugin_works_end_to_end_with_sql_cache() {
    use crate::auth::otp::{OtpIssueOptions, OtpPlugin, OtpService};

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await
        .unwrap();
    let otp = running.require_state::<OtpService>().unwrap();
    let issued = otp
        .issue("login", "user:sql", OtpIssueOptions::new())
        .await
        .unwrap();
    otp.verify("login", "user:sql", &issued.code).await.unwrap();
    running.shutdown().await.unwrap();
}

#[cfg(feature = "session-lease")]
#[tokio::test]
async fn device_lease_plugin_works_end_to_end_with_sql_cache() {
    use crate::session::lease::{DeviceLease, DeviceLeaseError, DeviceLeasePlugin};
    use kxed_core::Uid;
    use std::time::Duration;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(DeviceLeasePlugin::new())
        .boot()
        .await
        .unwrap();
    let lease_svc = running.require_state::<DeviceLease>().unwrap();
    let uid = Uid::from("u_sql_1");
    let lease = lease_svc
        .acquire(&uid, "dev-a", Duration::from_secs(30))
        .await
        .unwrap();
    assert!(matches!(
        lease_svc
            .acquire(&uid, "dev-b", Duration::from_secs(30))
            .await,
        Err(DeviceLeaseError::Taken { .. })
    ));
    lease_svc
        .renew(&lease, Duration::from_secs(60))
        .await
        .unwrap();
    let taken = Box::pin(lease_svc.takeover(&uid, "dev-b", Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(
        lease_svc.holder(&uid).await.unwrap().as_deref(),
        Some("dev-b")
    );
    assert!(matches!(
        lease_svc.renew(&lease, Duration::from_secs(30)).await,
        Err(DeviceLeaseError::Lost)
    ));
    assert_eq!(taken.device(), "dev-b");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cache_plugin_with_custom_table_prefix_isolates_sql_tables() {
    use crate::cache::DEFAULT_ENTRIES_TABLE;
    use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
    use std::time::Duration;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new().with_table_prefix("acme_"))
        .boot()
        .await
        .unwrap();
    let cache = running.require_state::<Cache>().unwrap();
    let db = running.require_state::<DatabaseConnection>().unwrap();

    cache.insert("k1", &b"v1"[..]).await.unwrap();
    assert_eq!(cache.get("k1").await.unwrap().as_deref(), Some(&b"v1"[..]));
    assert_eq!(
        cache
            .increment("cnt", 3, Duration::from_secs(60))
            .await
            .unwrap(),
        3
    );
    let lock = cache
        .try_lock("lk", Duration::from_secs(30))
        .await
        .unwrap()
        .expect("lock acquired");
    assert!(lock.release().await.unwrap());
    let board = cache.sorted("lb");
    board.add("alice", 100).await.unwrap();
    assert_eq!(board.top(1).await.unwrap(), vec![("alice".to_owned(), 100)]);

    let custom_count = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM acme_cache_entries".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(custom_count.try_get_by_index::<i64>(0).unwrap(), 2);

    let default_exists = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT name FROM sqlite_master WHERE type = 'table' AND name = '{DEFAULT_ENTRIES_TABLE}'"),
        ))
        .await
        .unwrap();
    assert!(default_exists.is_none());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cache_plugin_rejects_invalid_table_prefix() {
    let err = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new().with_table_prefix("bad;drop_"))
        .boot()
        .await
        .err()
        .expect("invalid table prefix must fail");
    assert!(err.to_string().contains("cache"), "{err}");
}

#[tokio::test]
async fn sqlite_cache_long_index_names() {
    verify_long_index_names("sqlite::memory:").await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn shared_database_cache_long_index_names() {
    verify_long_index_names(&std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap()).await;
}

async fn verify_long_index_names(url: &str) {
    use crate::cache::{CacheTables, SqlCacheStore, cache_migrations_for};
    use crate::seaorm::{SqlDialect, dialect, index_exists};
    use sea_orm::{ConnectOptions, ConnectionTrait, Database, SqlErr};
    use sea_orm_migration::SchemaManager;
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut options = ConnectOptions::new(url);
    options.max_connections(1);
    let db = Database::connect(options).await.unwrap();
    let dialect = dialect(&db).await.unwrap();
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let prefix = format!("tenant_{seed:x}_");
    let stem = format!("{prefix:0<62}");
    let manager = SchemaManager::new(&db);
    for tables in [
        CacheTables::with_prefix(&format!("{prefix:0<45}")).unwrap(),
        CacheTables::new(
            format!("{stem}a"),
            format!("{stem}b"),
            format!("{stem}c"),
            format!("{stem}d"),
        )
        .unwrap(),
        CacheTables::new(
            stem.clone(),
            format!("{stem}_"),
            format!("{stem}m"),
            format!("{prefix:0<61}z"),
        )
        .unwrap(),
    ] {
        SqlCacheStore::migrate_with_tables(&db, &tables)
            .await
            .unwrap();
        let names = tables.index_names(dialect);
        let all = [
            &tables.entries,
            &tables.locks,
            &tables.meta,
            &tables.sorted_sets,
        ];
        let keys = [
            (&tables.entries, "expiry"),
            (&tables.locks, "expiry"),
            (&tables.sorted_sets, "rank"),
            (&tables.sorted_sets, "expiry"),
        ];
        for ((table, suffix), name) in keys.into_iter().zip(&names) {
            let full = format!("{table}_{suffix}");
            match dialect {
                SqlDialect::Sqlite => assert_eq!(*name, full),
                SqlDialect::Postgres => {
                    assert!(name.len() <= 63 && !all.contains(&name));
                    if table.len() < 62 {
                        assert_eq!(name, &full[..full.len().min(63)]);
                    }
                }
                _ => {
                    assert!(name.len() <= 64);
                    if full.len() <= 64 {
                        assert_eq!(*name, full);
                    }
                }
            }
            assert!(
                index_exists(&db, table, name).await.unwrap(),
                "{table}.{name}"
            );
        }
        assert_ne!(names[2], names[3]);
        let shadow = format!("{prefix}shadow");
        if !dialect.is_mysql_family() {
            db.execute_unprepared(&format!("CREATE TEMP TABLE {shadow} (id BIGINT)"))
                .await
                .unwrap();
            let schema = if dialect == SqlDialect::Sqlite {
                "temp."
            } else {
                ""
            };
            db.execute_unprepared(&format!(
                "CREATE UNIQUE INDEX {schema}{} ON {shadow} (id)",
                names[2]
            ))
            .await
            .unwrap();
        }
        let migrations = cache_migrations_for(tables.clone()).unwrap();
        migrations[1].down(&manager).await.unwrap();
        assert!(
            !index_exists(&db, &tables.sorted_sets, &names[3])
                .await
                .unwrap()
        );
        migrations[1].up(&manager).await.unwrap();
        SqlCacheStore::migrate_with_tables(&db, &tables)
            .await
            .unwrap();
        assert!(
            index_exists(&db, &tables.sorted_sets, &names[3])
                .await
                .unwrap()
        );
        if !dialect.is_mysql_family() {
            let insert = format!("INSERT INTO {shadow} VALUES (1)");
            db.execute_unprepared(&insert).await.unwrap();
            let error = db.execute_unprepared(&insert).await.unwrap_err();
            assert!(matches!(
                error.sql_err(),
                Some(SqlErr::UniqueConstraintViolation(_))
            ));
            db.execute_unprepared(&format!("DROP TABLE {shadow}"))
                .await
                .unwrap();
        }
        migrations[0].down(&manager).await.unwrap();
    }
    db.close().await.unwrap();
}

mod custom_backend;
mod storage_defaults;
