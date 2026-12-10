use super::{unavailable, SeaOrmAccountService};
use crate::fly::account::AccountError;
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, Statement, Value};

const TIDB: &str = "tidb:";
// 复制自 kxed-core 的 `table_identity`（Fly 不依赖 kxed-core），两侧用例逐字核对 core 同目录的 `table_identity.txt`。
const POSTGRES_TABLE: &str = "SELECT concat(current_database(), '/', (SELECT system_identifier FROM pg_control_system()), '/', to_regclass($1)::oid)";
const TIDB_TABLE: &str = "SELECT CAST(CONCAT('tidb:', DATABASE(), '/', TIDB_TABLE_ID) AS CHAR) FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?";
const MYSQL_TABLE: &str = "SELECT CAST(CONCAT('mysql:', @@server_uuid, '/', DATABASE()) AS CHAR)";
const SQLITE_FILE: &str = "SELECT file FROM pragma_database_list WHERE name = 'main'";
const VERSION: &str = "SELECT CAST(VERSION() AS CHAR)";

impl SeaOrmAccountService {
    pub(super) async fn same_database(
        &self,
        txn: &DatabaseTransaction,
    ) -> Result<(), AccountError> {
        if txn.get_database_backend() == self.db.get_database_backend() {
            let table = self.table_identity().await?;
            let tidb = table
                .as_deref()
                .is_some_and(|table| table.starts_with(TIDB));
            let caller = caller_identity(txn, &self.tables.users, tidb)
                .await
                .map_err(unavailable)?;
            let same = match (table, caller) {
                (Some(table), Some(caller)) => table == caller,
                (None, None) => txn.get_database_backend() == DbBackend::Sqlite,
                _ => false,
            };
            if same {
                return Ok(());
            }
        }
        tracing::warn!(
            target: "kxed::livecell",
            "Fly account deletion inside the caller's transaction was refused; the transaction is on another database than the account table"
        );
        Err(AccountError::WrongDatabase)
    }

    pub(super) async fn table_identity(&self) -> Result<Option<String>, AccountError> {
        if let Some(known) = self.table.get() {
            return Ok(known.clone());
        }
        let found = identity_of(&self.db, &self.tables.users)
            .await
            .map_err(unavailable)?;
        let settled = match self.db.get_database_backend() {
            DbBackend::Postgres => found.as_deref().is_some_and(|found| !found.ends_with('/')),
            DbBackend::MySql => found.is_some(),
            _ => true,
        };
        if settled {
            let _ = self.table.set(found.clone());
        }
        Ok(found)
    }
}

async fn identity_of<C: ConnectionTrait>(
    db: &C,
    users_table: &str,
) -> Result<Option<String>, DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return caller_identity(db, users_table, false).await;
    }
    let version = first_text(db, Statement::from_string(DbBackend::MySql, VERSION)).await?;
    let tidb = version.is_some_and(|version| version.contains("TiDB"));
    caller_identity(db, users_table, tidb).await
}

async fn caller_identity<C: ConnectionTrait>(
    db: &C,
    users_table: &str,
    tidb: bool,
) -> Result<Option<String>, DbErr> {
    let backend = db.get_database_backend();
    let table = [Value::from(users_table)];
    let statement = match backend {
        DbBackend::Postgres => Statement::from_sql_and_values(backend, POSTGRES_TABLE, table),
        DbBackend::MySql if tidb => Statement::from_sql_and_values(backend, TIDB_TABLE, table),
        DbBackend::MySql => Statement::from_string(backend, MYSQL_TABLE),
        _ => Statement::from_string(backend, SQLITE_FILE),
    };
    first_text(db, statement).await
}

async fn first_text<C: ConnectionTrait>(
    db: &C,
    statement: Statement,
) -> Result<Option<String>, DbErr> {
    let identity = match db.query_one_raw(statement).await? {
        Some(row) => row.try_get_by_index::<Option<String>>(0)?,
        None => None,
    };
    Ok(identity.filter(|identity| !identity.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::{MYSQL_TABLE, POSTGRES_TABLE, SQLITE_FILE, TIDB_TABLE, VERSION};

    #[test]
    fn the_identity_queries_match_the_core_list() {
        let list = include_str!(
            "../../../../../../crates/core/src/handler/error/database/table_identity.txt"
        );
        let listed: Vec<(&str, &str)> = list
            .lines()
            .map(|line| line.split_once(' ').expect("`<name> <sql>`"))
            .collect();
        let used = [
            ("postgres", POSTGRES_TABLE),
            ("tidb", TIDB_TABLE),
            ("mysql", MYSQL_TABLE),
            ("sqlite", SQLITE_FILE),
            ("version", VERSION),
        ];
        assert_eq!(listed, used);
    }
}
