use crate::auth::{AuthTables, SqlAuthStore};
use crate::cache::{CacheTables, SqlCacheStore};
use crate::reliable_push::{ReliablePushTables, SqlPush};
use crate::session::{SessionTables, SqlSessionStore};
use crate::state_machine::{SqlStateMachineStore, StateMachineTables};
use crate::webhook::{SqlWebhookOutboxStore, WebhookTables};
use kxed_core::audit::ActorIdKind;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend};
use std::time::{SystemTime, UNIX_EPOCH};

#[tokio::test]
async fn migrate_repairs_each_plugin_index() {
    verify(Database::connect("sqlite::memory:").await.unwrap()).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn shared_database_migrate_repairs_each_plugin_index() {
    let url = std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap();
    verify(Database::connect(url).await.unwrap()).await;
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
    macro_rules! check {
        ($migrate:expr, $( $table:expr => [$($index:expr),+] ),+ $(,)?) => {{
            $migrate.await.unwrap();
            $(
                for name in [$($index),+] {
                    let table = &$table;
                    let drop = if db.get_database_backend() == DbBackend::MySql {
                        format!("DROP INDEX {name} ON {table}")
                    } else {
                        format!("DROP INDEX {name}")
                    };
                    db.execute_unprepared(&drop).await.unwrap();
                    $migrate.await.unwrap();
                    assert!(crate::seaorm::schema_current(&db, &[] as &[&str], &[&name]).await.unwrap(), "{table}.{name}");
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
        cache.entries => [cache.entries_expiry_index()],
        cache.locks => [cache.locks_expiry_index()],
        cache.sorted_sets => [cache.sorted_rank_index(), cache.sorted_expiry_index()],
    );
    for table in [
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
