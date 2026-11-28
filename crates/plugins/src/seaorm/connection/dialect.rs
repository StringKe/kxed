use crate::seaorm::AsConnection;
use kxed_core::audit::{SqlDialect, MYSQL_VERSION_QUERY};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};

/// 连接实际对应的 SQL 方言。SeaORM 对 TiDB 报告 `DbBackend::MySql`，MySQL 协议连接因此多执行一次 `MYSQL_VERSION_QUERY` 区分 MySQL 与 TiDB。
pub async fn dialect(db: &impl AsConnection) -> Result<SqlDialect, DbErr> {
    detect(db.as_connection()).await
}

pub(crate) async fn detect(db: &impl ConnectionTrait) -> Result<SqlDialect, DbErr> {
    match db.get_database_backend() {
        DbBackend::Postgres => Ok(SqlDialect::Postgres),
        DbBackend::Sqlite => Ok(SqlDialect::Sqlite),
        DbBackend::MySql => {
            let statement = Statement::from_string(DbBackend::MySql, MYSQL_VERSION_QUERY);
            let row = db
                .query_one_raw(statement)
                .await?
                .ok_or_else(|| DbErr::RecordNotFound("VERSION() returned no row".to_owned()))?;
            let version: String = row.try_get("", "version")?;
            Ok(SqlDialect::from_mysql_version(&version))
        }
        other => Err(DbErr::BackendNotSupported {
            db: other.as_str(),
            ctx: "kxed SQL dialect",
        }),
    }
}
