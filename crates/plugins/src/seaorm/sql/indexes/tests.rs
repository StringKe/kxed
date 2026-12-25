use crate::auth::{AuthTables, SqlAuthStore};
use crate::cache::{CacheTables, SqlCacheStore, cache_migrations_for};
use crate::reliable_push::{ReliablePushTables, SqlPush};
use crate::seaorm::index_exists;
use crate::session::{SessionTables, SqlSessionStore};
use crate::state_machine::{SqlStateMachineStore, StateMachineTables};
use crate::webhook::{SqlWebhookOutboxStore, WebhookTables};
use kxed_core::audit::ActorIdKind;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, SqlErr, TransactionTrait};
use sea_orm_migration::SchemaManager;
use std::time::{SystemTime, UNIX_EPOCH};

#[tokio::test]
async fn migrate_repairs_each_plugin_index() {
    verify(Database::connect("sqlite::memory:").await.unwrap()).await;
}

#[tokio::test]
async fn cache_migration_rechecks_ownership_after_a_concurrent_writer() {
    let root = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        root.path().join("cache.sqlite").display()
    );
    let db = Database::connect(&url).await.unwrap();
    let tables = CacheTables::default();
    SqlCacheStore::migrate(&db).await.unwrap();
    db.execute_unprepared("CREATE TABLE other (id INTEGER)")
        .await
        .unwrap();
    let mut options = sea_orm::ConnectOptions::new(url);
    options.map_sqlx_sqlite_opts(|sqlite| sqlite.busy_timeout(std::time::Duration::ZERO));
    let worker = Database::connect(options).await.unwrap();
    let manager = SchemaManager::new(&worker);
    let migrations = cache_migrations_for(tables.clone()).unwrap();
    let rank = format!("{}_rank", tables.sorted_sets);
    let writer = db.begin().await.unwrap();
    writer
        .execute_unprepared(&format!("DROP INDEX {rank}"))
        .await
        .unwrap();
    writer
        .execute_unprepared(&format!("CREATE INDEX {rank} ON other (id)"))
        .await
        .unwrap();
    let error = migrations[1].down(&manager).await.unwrap_err();
    assert!(
        kxed_core::database::ErrorCause::of(&error).transient,
        "{error}"
    );
    writer.commit().await.unwrap();
    assert!(migrations[1].down(&manager).await.is_err());
    assert!(index_exists(&worker, "other", &rank).await.unwrap());
    drop_index(&db, "other", &rank).await;
    migrations[1].up(&manager).await.unwrap();
    assert!(
        index_exists(&worker, &tables.sorted_sets, &rank)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn cache_rollback_keeps_temporary_indexes_and_the_outer_transaction() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = CacheTables::default();
    SqlCacheStore::migrate(&db).await.unwrap();
    db.execute_unprepared("CREATE TEMP TABLE history (id INTEGER, code INTEGER)")
        .await
        .unwrap();
    let rank = format!("{}_rank", tables.sorted_sets);
    let expiry = format!("{}_expiry", tables.sorted_sets);
    for (name, column) in [(&rank, "id"), (&expiry, "code")] {
        db.execute_unprepared(&format!(
            "CREATE UNIQUE INDEX temp.{name} ON history ({column})"
        ))
        .await
        .unwrap();
    }
    db.execute_unprepared("INSERT INTO history VALUES (1, 1)")
        .await
        .unwrap();
    let migrations = cache_migrations_for(tables.clone()).unwrap();
    let transaction = db.begin().await.unwrap();
    migrations[1]
        .down(&SchemaManager::new(&transaction))
        .await
        .unwrap();
    assert!(
        !index_exists(&transaction, &tables.sorted_sets, &expiry)
            .await
            .unwrap()
    );
    for values in ["1, 2", "2, 1"] {
        let error = transaction
            .execute_unprepared(&format!("INSERT INTO history VALUES ({values})"))
            .await
            .unwrap_err();
        assert!(matches!(
            error.sql_err(),
            Some(SqlErr::UniqueConstraintViolation(_))
        ));
    }
    transaction.rollback().await.unwrap();
    assert!(
        index_exists(&db, &tables.sorted_sets, &expiry)
            .await
            .unwrap()
    );
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn shared_database_migrate_repairs_each_plugin_index() {
    let url = std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap();
    verify(Database::connect(url).await.unwrap()).await;
}

async fn drop_index(db: &DatabaseConnection, table: &str, name: &str) {
    let sql = if db.get_database_backend() == DbBackend::MySql {
        format!("DROP INDEX {name} ON {table}")
    } else {
        format!("DROP INDEX {name}")
    };
    db.execute_unprepared(&sql).await.unwrap();
}

async fn verify(db: DatabaseConnection) {
    let prefix = format!(
        "p{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let auth = AuthTables::with_prefix(&prefix).unwrap();
    let cache = CacheTables::with_prefix(&prefix).unwrap();
    let push = ReliablePushTables::with_prefix(&prefix).unwrap();
    let session = SessionTables::with_prefix(&prefix).unwrap();
    let state = StateMachineTables::with_prefix(&prefix).unwrap();
    let hooks = WebhookTables::with_prefix(&prefix).unwrap();
    let other = format!("{prefix}_other");
    db.execute_unprepared(&format!("CREATE TABLE {other} (id BIGINT NOT NULL)"))
        .await
        .unwrap();
    macro_rules! check {
        ($migrate:expr, $( $table:expr => [$($index:expr),+] ),+ $(,)?) => {{
            $migrate.await.unwrap();
            $(
                for name in [$($index),+] {
                    let table = &$table;
                    drop_index(&db, table, &name).await;
                    db.execute_unprepared(&format!("CREATE INDEX {name} ON {other} (id)")).await.unwrap();
                    let result = $migrate.await;
                    let local = db.get_database_backend() == DbBackend::MySql;
                    assert_eq!(result.is_ok(), local, "{table}.{name}: {result:?}");
                    assert!(index_exists(&db, &other, &name).await.unwrap());
                    assert_eq!(index_exists(&db, table, &name).await.unwrap(), local);
                    drop_index(&db, &other, &name).await;
                    $migrate.await.unwrap();
                    assert!(index_exists(&db, table, &name).await.unwrap(), "{table}.{name}");
                }
            )+
            $migrate.await.unwrap();
        }};
    }
    check!(
        SqlAuthStore::migrate_with_tables(&db, ActorIdKind::BigInt, &auth),
        auth.records => [format!("idx_{}_account", auth.records), format!("idx_{}_expiry", auth.records)],
    );
    check!(
        SqlSessionStore::migrate_with_tables(&db, &session),
        session.records => [session.records_expiry_index()],
        session.leases => [session.leases_expiry_index()],
    );
    check!(
        SqlStateMachineStore::migrate_with_tables(&db, &state),
        state.transitions => [state.transitions_idem_index()],
    );
    check!(
        SqlPush::migrate_with_tables(&db, &push),
        push.events => [push.events_expiry_index()],
    );
    check!(
        SqlWebhookOutboxStore::migrate_with_tables(&db, &hooks),
        hooks.outbox => [hooks.due_index(), hooks.owner_index()],
    );
    check!(
        SqlCacheStore::migrate_with_tables(&db, &cache),
        cache.entries => [format!("{}_expiry", cache.entries)],
        cache.locks => [format!("{}_expiry", cache.locks)],
        cache.sorted_sets => [format!("{}_rank", cache.sorted_sets), format!("{}_expiry", cache.sorted_sets)],
    );
    #[cfg(feature = "search")]
    {
        let search = crate::search::SearchSyncTables::with_prefix(&prefix).unwrap();
        check!(
            crate::search::sync::migrate_tables(&db, &search),
            search.outbox => [search.outbox_claim_index(), search.outbox_key_index(), search.outbox_owner_index()],
            search.dead_letter => [search.dead_letter_index_name()],
        );
        for table in [search.outbox, search.dead_letter, search.progress] {
            db.execute_unprepared(&format!("DROP TABLE {table}"))
                .await
                .unwrap();
        }
    }
    verify_idempotency(&db, &state).await;
    if db.get_database_backend() != DbBackend::MySql {
        verify_sorted_migration(&db, &cache, &other).await;
    }
    let migrations = cache_migrations_for(cache.clone()).unwrap();
    let manager = SchemaManager::new(&db);
    let table = &cache.sorted_sets;
    let rank = format!("{table}_rank");
    for kind in ["INDEX", "UNIQUE INDEX"] {
        drop_index(&db, table, &rank).await;
        db.execute_unprepared(&format!("CREATE {kind} {rank} ON {table} (member)"))
            .await
            .unwrap();
        assert!(migrations[1].down(&manager).await.is_err(), "{kind}");
        assert!(index_exists(&db, table, &rank).await.unwrap());
        assert!(
            index_exists(&db, table, &format!("{table}_expiry"))
                .await
                .unwrap()
        );
    }
    for table in [
        other,
        auth.records,
        auth.subjects,
        session.records,
        session.leases,
        state.transitions,
        state.instances,
        push.events,
        push.topics,
        hooks.outbox,
        cache.entries,
        cache.locks,
        cache.meta,
        cache.sorted_sets,
    ] {
        db.execute_unprepared(&format!("DROP TABLE {table}"))
            .await
            .unwrap();
    }
    db.close().await.unwrap();
}

async fn verify_idempotency(db: &DatabaseConnection, tables: &StateMachineTables) {
    let table = &tables.transitions;
    let name = tables.transitions_idem_index();
    let mut invalid = vec![
        format!("CREATE INDEX {name} ON {table} (machine, entity_id, idempotency_key)"),
        format!("CREATE UNIQUE INDEX {name} ON {table} (machine, entity_id, event)"),
    ];
    if db.get_database_backend() != DbBackend::MySql {
        invalid.extend([
            format!("CREATE UNIQUE INDEX {name} ON {table} (machine, entity_id, idempotency_key) WHERE version > 10"),
            format!("CREATE UNIQUE INDEX {name} ON {table} (machine, entity_id, idempotency_key, length(event))"),
        ]);
    }
    for sql in &invalid {
        drop_index(db, table, &name).await;
        db.execute_unprepared(sql).await.unwrap();
        assert!(
            SqlStateMachineStore::migrate_with_tables(db, tables)
                .await
                .is_err(),
            "{sql}"
        );
        assert!(index_exists(db, table, &name).await.unwrap());
    }
    drop_index(db, table, &name).await;
    let include = if db.get_database_backend() == DbBackend::Postgres {
        " INCLUDE (event)"
    } else {
        ""
    };
    db.execute_unprepared(&format!(
        "CREATE UNIQUE INDEX {name} ON {table} (idempotency_key DESC, machine, entity_id){include}"
    ))
    .await
    .unwrap();
    SqlStateMachineStore::migrate_with_tables(db, tables)
        .await
        .unwrap();
    let insert = |version| {
        format!(
            "INSERT INTO {table} (machine, entity_id, version, from_state, to_state, event, \
             idempotency_key, metadata, data, occurred_at) \
             VALUES ('workflow','a',{version},'a','b','start','key','{{}}','{{}}',0)"
        )
    };
    db.execute_unprepared(&insert(1)).await.unwrap();
    let error = db.execute_unprepared(&insert(2)).await.unwrap_err();
    assert!(matches!(
        error.sql_err(),
        Some(SqlErr::UniqueConstraintViolation(_))
    ));
}

async fn verify_sorted_migration(db: &DatabaseConnection, tables: &CacheTables, other: &str) {
    let migrations = cache_migrations_for(tables.clone()).unwrap();
    let manager = SchemaManager::new(db);
    let rank = format!("{}_rank", tables.sorted_sets);
    let expiry = format!("{}_expiry", tables.sorted_sets);
    drop_index(db, &tables.sorted_sets, &rank).await;
    db.execute_unprepared(&format!("CREATE INDEX {rank} ON {other} (id)"))
        .await
        .unwrap();
    assert!(migrations[1].up(&manager).await.is_err());
    assert!(migrations[1].down(&manager).await.is_err());
    assert!(index_exists(db, other, &rank).await.unwrap());
    assert!(
        index_exists(db, &tables.sorted_sets, &expiry)
            .await
            .unwrap()
    );
    drop_index(db, other, &rank).await;
    migrations[1].up(&manager).await.unwrap();
    drop_index(db, &tables.sorted_sets, &expiry).await;
    db.execute_unprepared(&format!("CREATE INDEX {expiry} ON {other} (id)"))
        .await
        .unwrap();
    migrations[1].down(&manager).await.unwrap();
    assert!(index_exists(db, other, &expiry).await.unwrap());
    assert!(migrations[1].up(&manager).await.is_err());
    drop_index(db, other, &expiry).await;
    migrations[1].up(&manager).await.unwrap();
    assert!(index_exists(db, &tables.sorted_sets, &rank).await.unwrap());
    assert!(
        index_exists(db, &tables.sorted_sets, &expiry)
            .await
            .unwrap()
    );
}
