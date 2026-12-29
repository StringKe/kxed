//! 基于数据库统一时钟的多方言租约 SQL 构造（SQLite、PostgreSQL、MySQL/TiDB）。

use sea_orm::{DbBackend, DbErr, Statement};

pub(super) fn db_now_ms_expr(backend: DbBackend) -> Result<&'static str, DbErr> {
    match backend {
        DbBackend::Postgres => {
            Ok("CAST(FLOOR(EXTRACT(EPOCH FROM clock_timestamp()) * 1000) AS BIGINT)")
        }
        DbBackend::MySql => {
            Ok("CAST(FLOOR(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000) AS SIGNED)")
        }
        DbBackend::Sqlite => {
            Ok("CAST(ROUND((julianday('now') - 2440587.5) * 86400000.0) AS INTEGER)")
        }
        other => Err(DbErr::BackendNotSupported {
            db: other.as_str(),
            ctx: "kxed WorkerLease",
        }),
    }
}

pub(super) fn create_table_stmt(backend: DbBackend, table: &str) -> Result<Statement, DbErr> {
    // 仅在已知方言上生成标准 DDL；表名在 WorkerLeaseStore::new 中已校验为合法标识符。
    let _ = db_now_ms_expr(backend)?;
    let sql = format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
            lease_key VARCHAR(191) NOT NULL PRIMARY KEY, \
            owner_id VARCHAR(128) NOT NULL, \
            fencing_token BIGINT NOT NULL, \
            claimed_at_ms BIGINT NOT NULL, \
            expires_at_ms BIGINT NOT NULL, \
            updated_at_ms BIGINT NOT NULL\
        )"
    );
    Ok(Statement::from_string(backend, sql))
}

pub(super) fn select_now_ms_stmt(backend: DbBackend) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    Ok(Statement::from_string(
        backend,
        format!("SELECT {now} AS now_ms"),
    ))
}

pub(super) fn takeover_expired_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
    ttl_ms: i64,
) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    let sql = match backend {
        DbBackend::Postgres => format!(
            "UPDATE {table} \
             SET owner_id = $1, \
                 fencing_token = fencing_token + 1, \
                 claimed_at_ms = {now}, \
                 expires_at_ms = {now} + $2, \
                 updated_at_ms = {now} \
             WHERE lease_key = $3 AND expires_at_ms <= {now}"
        ),
        DbBackend::MySql | DbBackend::Sqlite => format!(
            "UPDATE {table} \
             SET owner_id = ?, \
                 fencing_token = fencing_token + 1, \
                 claimed_at_ms = {now}, \
                 expires_at_ms = {now} + ?, \
                 updated_at_ms = {now} \
             WHERE lease_key = ? AND expires_at_ms <= {now}"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [owner_id.into(), ttl_ms.into(), lease_key.into()],
    ))
}

pub(super) fn insert_fresh_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
    ttl_ms: i64,
) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    let sql = match backend {
        DbBackend::Postgres => format!(
            "INSERT INTO {table} \
             (lease_key, owner_id, fencing_token, claimed_at_ms, expires_at_ms, updated_at_ms) \
             VALUES ($1, $2, 1, {now}, {now} + $3, {now}) \
             ON CONFLICT (lease_key) DO NOTHING"
        ),
        DbBackend::Sqlite => format!(
            "INSERT INTO {table} \
             (lease_key, owner_id, fencing_token, claimed_at_ms, expires_at_ms, updated_at_ms) \
             VALUES (?, ?, 1, {now}, {now} + ?, {now}) \
             ON CONFLICT (lease_key) DO NOTHING"
        ),
        DbBackend::MySql => format!(
            "INSERT IGNORE INTO {table} \
             (lease_key, owner_id, fencing_token, claimed_at_ms, expires_at_ms, updated_at_ms) \
             VALUES (?, ?, 1, {now}, {now} + ?, {now})"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [lease_key.into(), owner_id.into(), ttl_ms.into()],
    ))
}

pub(super) fn select_lease_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
) -> Result<Statement, DbErr> {
    let sql = match backend {
        DbBackend::Postgres => format!(
            "SELECT lease_key, owner_id, fencing_token, claimed_at_ms, expires_at_ms \
             FROM {table} WHERE lease_key = $1 AND owner_id = $2"
        ),
        DbBackend::MySql | DbBackend::Sqlite => format!(
            "SELECT lease_key, owner_id, fencing_token, claimed_at_ms, expires_at_ms \
             FROM {table} WHERE lease_key = ? AND owner_id = ?"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [lease_key.into(), owner_id.into()],
    ))
}

pub(super) fn renew_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
    fencing_token: i64,
    ttl_ms: i64,
) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    let sql = match backend {
        DbBackend::Postgres => format!(
            "UPDATE {table} \
             SET expires_at_ms = {now} + $1, updated_at_ms = {now} \
             WHERE lease_key = $2 AND owner_id = $3 AND fencing_token = $4 AND expires_at_ms > {now}"
        ),
        DbBackend::MySql | DbBackend::Sqlite => format!(
            "UPDATE {table} \
             SET expires_at_ms = {now} + ?, updated_at_ms = {now} \
             WHERE lease_key = ? AND owner_id = ? AND fencing_token = ? AND expires_at_ms > {now}"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [
            ttl_ms.into(),
            lease_key.into(),
            owner_id.into(),
            fencing_token.into(),
        ],
    ))
}

pub(super) fn verify_owned_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
    fencing_token: i64,
) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    let sql = match backend {
        DbBackend::Postgres => format!(
            "SELECT 1 AS held FROM {table} \
             WHERE lease_key = $1 AND owner_id = $2 AND fencing_token = $3 AND expires_at_ms > {now}"
        ),
        DbBackend::MySql | DbBackend::Sqlite => format!(
            "SELECT 1 AS held FROM {table} \
             WHERE lease_key = ? AND owner_id = ? AND fencing_token = ? AND expires_at_ms > {now}"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [lease_key.into(), owner_id.into(), fencing_token.into()],
    ))
}

pub(super) fn verify_owned_for_update_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
    fencing_token: i64,
) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    let sql = match backend {
        DbBackend::Postgres => format!(
            "SELECT 1 AS held FROM {table} \
             WHERE lease_key = $1 AND owner_id = $2 AND fencing_token = $3 AND expires_at_ms > {now} \
             FOR UPDATE"
        ),
        DbBackend::MySql => format!(
            "SELECT 1 AS held FROM {table} \
             WHERE lease_key = ? AND owner_id = ? AND fencing_token = ? AND expires_at_ms > {now} \
             FOR UPDATE"
        ),
        DbBackend::Sqlite => format!(
            "SELECT 1 AS held FROM {table} \
             WHERE lease_key = ? AND owner_id = ? AND fencing_token = ? AND expires_at_ms > {now}"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [lease_key.into(), owner_id.into(), fencing_token.into()],
    ))
}

pub(super) fn release_stmt(
    backend: DbBackend,
    table: &str,
    lease_key: &str,
    owner_id: &str,
    fencing_token: i64,
) -> Result<Statement, DbErr> {
    let now = db_now_ms_expr(backend)?;
    let sql = match backend {
        DbBackend::Postgres => format!(
            "UPDATE {table} \
             SET expires_at_ms = 0, updated_at_ms = {now} \
             WHERE lease_key = $1 AND owner_id = $2 AND fencing_token = $3 AND expires_at_ms > 0"
        ),
        DbBackend::MySql | DbBackend::Sqlite => format!(
            "UPDATE {table} \
             SET expires_at_ms = 0, updated_at_ms = {now} \
             WHERE lease_key = ? AND owner_id = ? AND fencing_token = ? AND expires_at_ms > 0"
        ),
        other => {
            return Err(DbErr::BackendNotSupported {
                db: other.as_str(),
                ctx: "kxed WorkerLease",
            });
        }
    };
    Ok(Statement::from_sql_and_values(
        backend,
        sql,
        [lease_key.into(), owner_id.into(), fencing_token.into()],
    ))
}
