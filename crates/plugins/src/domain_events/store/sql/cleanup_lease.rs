use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::CleanupLease;
use crate::domain_events::tables::DomainEventTables;
use crate::seaorm::sql::statement;
use kxed_duration::fnv1a64;
use parking_lot::Mutex as SyncMutex;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement, TransactionTrait, Value,
};
use std::collections::HashSet;
use std::sync::LazyLock;

static LOCAL_CLEANUP_LOCKS: LazyLock<SyncMutex<HashSet<String>>> =
    LazyLock::new(|| SyncMutex::new(HashSet::new()));

fn release_local_lock(key: &str) {
    LOCAL_CLEANUP_LOCKS.lock().remove(key);
}

fn try_acquire_local_lock(key: &str) -> bool {
    LOCAL_CLEANUP_LOCKS.lock().insert(key.to_owned())
}

async fn local_lock_key(db: &DatabaseConnection, tables: &DomainEventTables) -> String {
    let backend = db.get_database_backend();
    let scope = match backend {
        DbBackend::Sqlite => sqlite_scope_key(db).await,
        DbBackend::Postgres => "postgres".to_owned(),
        DbBackend::MySql => "mysql".to_owned(),
        other => other.as_str().to_owned(),
    };
    format!("kxed:de_cleanup:{scope}:{}", tables.outbox)
}

async fn sqlite_scope_key(db: &DatabaseConnection) -> String {
    if let Ok(rows) = db
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA database_list".to_owned(),
        ))
        .await
    {
        for row in rows {
            let name = row.try_get::<String>("", "name").unwrap_or_default();
            let file = row.try_get::<String>("", "file").unwrap_or_default();
            if name == "main" && !file.trim().is_empty() {
                return format!("sqlite-file:{file}");
            }
        }
    }
    if let Ok(Some(row)) = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA application_id".to_owned(),
        ))
        .await
        && let Ok(existing) = row.try_get_by_index::<i64>(0)
    {
        if existing != 0 {
            return format!("sqlite-mem:{existing}");
        }
        let generated = (i64::from(kxed_utils::id::next_id()) & 0x7fff_ffff).max(1);
        let _ = db
            .execute_unprepared(&format!("PRAGMA application_id = {generated}"))
            .await;
        if let Ok(Some(confirmed)) = db
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "PRAGMA application_id".to_owned(),
            ))
            .await
            && let Ok(id) = confirmed.try_get_by_index::<i64>(0)
            && id != 0
        {
            return format!("sqlite-mem:{id}");
        }
    }
    "sqlite-default".to_owned()
}

pub(super) async fn acquire_cleanup_lease_sql(
    db: &DatabaseConnection,
    tables: &DomainEventTables,
) -> Result<Option<CleanupLease>, DomainEventError> {
    let local_key = local_lock_key(db, tables).await;
    if !try_acquire_local_lock(&local_key) {
        return Ok(None);
    }

    match db.get_database_backend() {
        DbBackend::MySql => acquire_mysql_cleanup_lease(db, &tables.outbox, local_key).await,
        DbBackend::Postgres => acquire_pg_cleanup_lease(db, &tables.outbox, local_key).await,
        _ => Ok(Some(CleanupLease::with_drop(move || {
            release_local_lock(&local_key);
        }))),
    }
}

async fn acquire_mysql_cleanup_lease(
    db: &DatabaseConnection,
    outbox_table: &str,
    local_key: String,
) -> Result<Option<CleanupLease>, DomainEventError> {
    let lock_name = format!("kxed:de_cleanup:{:016x}", fnv1a64(outbox_table.as_bytes()));
    let tx = match db.begin().await {
        Ok(tx) => tx,
        Err(err) => {
            release_local_lock(&local_key);
            return Err(DomainEventError::store("acquire_cleanup_lease", err));
        }
    };
    match query_mysql_try_lock(&tx, &lock_name).await {
        Ok(true) => {
            let drop_key = local_key.clone();
            let release_key = local_key;
            Ok(Some(CleanupLease::with_callbacks(
                move || release_local_lock(&drop_key),
                move || {
                    Box::pin(async move {
                        let _ = tx
                            .query_one_raw(statement(
                                DbBackend::MySql,
                                "SELECT RELEASE_LOCK(?)",
                                vec![Value::from(lock_name)],
                            ))
                            .await;
                        let _ = tx.rollback().await;
                        release_local_lock(&release_key);
                    })
                },
            )))
        }
        Ok(false) => {
            let _ = tx.rollback().await;
            release_local_lock(&local_key);
            Ok(None)
        }
        Err(err) => {
            let _ = tx.rollback().await;
            release_local_lock(&local_key);
            Err(DomainEventError::store("acquire_cleanup_lease", err))
        }
    }
}

async fn acquire_pg_cleanup_lease(
    db: &DatabaseConnection,
    outbox_table: &str,
    local_key: String,
) -> Result<Option<CleanupLease>, DomainEventError> {
    let key_i64 = fnv1a64(format!("kxed:de_cleanup:{outbox_table}").as_bytes()) as i64;
    let tx = match db.begin().await {
        Ok(tx) => tx,
        Err(err) => {
            release_local_lock(&local_key);
            return Err(DomainEventError::store("acquire_cleanup_lease", err));
        }
    };
    match query_pg_try_lock(&tx, key_i64).await {
        Ok(true) => {
            let drop_key = local_key.clone();
            let release_key = local_key;
            Ok(Some(CleanupLease::with_callbacks(
                move || release_local_lock(&drop_key),
                move || {
                    Box::pin(async move {
                        let _ = tx
                            .query_one_raw(statement(
                                DbBackend::Postgres,
                                "SELECT pg_advisory_unlock(?)",
                                vec![Value::from(key_i64)],
                            ))
                            .await;
                        let _ = tx.rollback().await;
                        release_local_lock(&release_key);
                    })
                },
            )))
        }
        Ok(false) => {
            let _ = tx.rollback().await;
            release_local_lock(&local_key);
            Ok(None)
        }
        Err(err) => {
            let _ = tx.rollback().await;
            release_local_lock(&local_key);
            Err(DomainEventError::store("acquire_cleanup_lease", err))
        }
    }
}

async fn query_mysql_try_lock(
    tx: &sea_orm::DatabaseTransaction,
    lock_name: &str,
) -> Result<bool, DbErr> {
    let row = tx
        .query_one_raw(statement(
            DbBackend::MySql,
            "SELECT GET_LOCK(?, 0)",
            vec![Value::from(lock_name.to_owned())],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let val = row
        .try_get_by_index::<Option<i64>>(0)
        .or_else(|_| {
            row.try_get_by_index::<Option<i32>>(0)
                .map(|v| v.map(i64::from))
        })
        .unwrap_or(None);
    Ok(val == Some(1))
}

async fn query_pg_try_lock(tx: &sea_orm::DatabaseTransaction, key_i64: i64) -> Result<bool, DbErr> {
    let row = tx
        .query_one_raw(statement(
            DbBackend::Postgres,
            "SELECT pg_try_advisory_lock(?)",
            vec![Value::from(key_i64)],
        ))
        .await?;
    Ok(row.and_then(|r| r.try_get_by_index::<bool>(0).ok()) == Some(true))
}
