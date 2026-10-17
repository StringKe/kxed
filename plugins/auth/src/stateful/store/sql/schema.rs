use super::{begin_detached, dialect, unavailable, AuthError};
use kxed_core::audit::{audit_column_definitions, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use kxed_plugin_seaorm::{lock_for_ddl, schema_current};
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionOptions};

const INDEXES: [&str; 2] = ["kxed_auth_record_account", "kxed_auth_record_expiry"];

/// 结构完整时只读目录，不执行 DDL；缺结构时 PostgreSQL 在带 `lock_timeout` 的事务里建，遇写事务持锁时失败而不是排队。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    kind: ActorIdKind,
) -> Result<(), AuthError> {
    if schema_current(database, &probes(), &INDEXES)
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let dialect = dialect(database).await?;
    if dialect == SqlDialect::Postgres {
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        lock_for_ddl(&transaction, (1803052388, 1635087464))
            .await
            .map_err(unavailable)?;
        create(&transaction, dialect, kind).await?;
        transaction.commit().await.map_err(unavailable)
    } else {
        create(database, dialect, kind).await
    }
}

fn probes() -> [String; 2] {
    let audit = AUDIT_COLUMNS.join(", ");
    [
        format!("SELECT namespace, account, {audit} FROM kxed_auth_subjects WHERE 1 = 0"),
        format!(
            "SELECT namespace, id, account, device, expires_at, idle_seconds, last_seen_at, \
             cookie_id, body, {audit} FROM kxed_auth_records WHERE 1 = 0"
        ),
    ]
}

async fn create(
    database: &impl ConnectionTrait,
    dialect: SqlDialect,
    kind: ActorIdKind,
) -> Result<(), AuthError> {
    let mysql = dialect.is_mysql_family();
    let audit = audit_column_definitions(dialect, kind);
    let options = if mysql {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
    } else {
        ""
    };
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_auth_subjects (
    namespace VARCHAR(64) NOT NULL, account VARCHAR(64) NOT NULL,
    {audit},
    PRIMARY KEY (namespace, account)
){options}"
        ))
        .await
        .map_err(unavailable)?;
    let indexes = if mysql {
        ", INDEX kxed_auth_record_account (namespace, account), INDEX kxed_auth_record_expiry (namespace, expires_at)"
    } else {
        ""
    };
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_auth_records (
    namespace VARCHAR(64) NOT NULL, id VARCHAR(32) NOT NULL, account VARCHAR(64) NOT NULL,
    device VARCHAR(128) NOT NULL, expires_at BIGINT NOT NULL, idle_seconds BIGINT NOT NULL,
    last_seen_at BIGINT NOT NULL, cookie_id VARCHAR(256) NULL, body TEXT NOT NULL,
    {audit},
    PRIMARY KEY (namespace, id){indexes}
){options}"
        ))
        .await
        .map_err(unavailable)?;
    if !mysql {
        for (name, column) in [("account", "account"), ("expiry", "expires_at")] {
            database
                .execute_unprepared(&format!(
                    "CREATE INDEX IF NOT EXISTS kxed_auth_record_{name} ON kxed_auth_records (namespace, {column})"
                ))
                .await
                .map_err(unavailable)?;
        }
    }
    Ok(())
}
