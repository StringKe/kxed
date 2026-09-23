use super::{unavailable, AuthError};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, TransactionTrait};

pub(super) async fn migrate(database: &DatabaseConnection) -> Result<(), AuthError> {
    if database.get_database_backend() == DbBackend::Postgres {
        let transaction = database.begin().await.map_err(unavailable)?;
        transaction
            .execute_unprepared("SELECT pg_advisory_xact_lock(1803052388, 1635087464)")
            .await
            .map_err(unavailable)?;
        create(&transaction).await?;
        transaction.commit().await.map_err(unavailable)
    } else {
        create(database).await
    }
}

async fn create(database: &impl ConnectionTrait) -> Result<(), AuthError> {
    let mysql = database.get_database_backend() == DbBackend::MySql;
    let options = if mysql {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
    } else {
        ""
    };
    database.execute_unprepared(&format!("CREATE TABLE IF NOT EXISTS kxed_auth_accounts (
        namespace VARCHAR(64) NOT NULL, account VARCHAR(64) NOT NULL, PRIMARY KEY (namespace, account)
    ){options}")).await.map_err(unavailable)?;
    let indexes = if mysql {
        ", INDEX kxed_auth_account (namespace, account), INDEX kxed_auth_expiry (namespace, expires_at)"
    } else {
        ""
    };
    database
        .execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS kxed_auth_sessions (
        namespace VARCHAR(64) NOT NULL, id VARCHAR(32) NOT NULL, account VARCHAR(64) NOT NULL,
        device VARCHAR(128) NOT NULL, expires_at BIGINT NOT NULL, idle_seconds BIGINT NOT NULL,
        last_seen_at BIGINT NOT NULL, body TEXT NOT NULL, PRIMARY KEY (namespace, id){indexes}
    ){options}"
        ))
        .await
        .map_err(unavailable)?;
    if !mysql {
        for (name, column) in [("account", "account"), ("expiry", "expires_at")] {
            database.execute_unprepared(&format!("CREATE INDEX IF NOT EXISTS kxed_auth_{name} ON kxed_auth_sessions (namespace, {column})")).await.map_err(unavailable)?;
        }
    }
    Ok(())
}
