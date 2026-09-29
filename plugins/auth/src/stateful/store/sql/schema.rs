use super::{begin_detached, dialect, unavailable, AuthError};
use kxed_core::audit::{audit_column_definitions, ActorIdKind, SqlDialect};
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionOptions};

pub(super) async fn migrate(
    database: &DatabaseConnection,
    kind: ActorIdKind,
) -> Result<(), AuthError> {
    let dialect = dialect(database).await?;
    if dialect == SqlDialect::Postgres {
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        transaction
            .execute_unprepared("SELECT pg_advisory_xact_lock(1803052388, 1635087464)")
            .await
            .map_err(unavailable)?;
        create(&transaction, dialect, kind).await?;
        transaction.commit().await.map_err(unavailable)
    } else {
        create(database, dialect, kind).await
    }
}

async fn create(
    database: &impl ConnectionTrait,
    dialect: SqlDialect,
    kind: ActorIdKind,
) -> Result<(), AuthError> {
    let mysql = dialect.mysql_family();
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
