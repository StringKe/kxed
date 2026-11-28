use crate::SearchError;
use kxed_core::audit::MYSQL_VERSION_QUERY;
use kxed_core::server_version::Server;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use kxed_plugin_seaorm::SqlDialect;

/// 回表数据库低于下限时拒绝；版本读不到或形态认不出来时放行，只有确认过旧才让 Search 起不来。
pub(super) async fn ensure_floor(
    db: &DatabaseConnection,
    dialect: SqlDialect,
) -> Result<(), SearchError> {
    let (server, query, column) = match dialect {
        SqlDialect::Postgres => (
            Server::Postgres,
            "SHOW server_version_num",
            "server_version_num",
        ),
        SqlDialect::MySql | SqlDialect::TiDb => (Server::Mysql, MYSQL_VERSION_QUERY, "version"),
        SqlDialect::Sqlite => return Ok(()),
    };
    let backend = db.get_database_backend();
    debug_assert!(matches!(backend, DbBackend::Postgres | DbBackend::MySql));
    let row = db
        .query_one_raw(Statement::from_string(backend, query))
        .await
        .map_err(|error| SearchError::database("search server version", &error))?;
    let raw = row
        .and_then(|row| row.try_get::<String>("", column).ok())
        .unwrap_or_default();
    server.ensure(&raw).map_err(|message| {
        tracing::error!(%message, "search database is below the supported floor");
        SearchError::unsupported(
            "the search database is older than the supported floor: PostgreSQL 14, MySQL 8.0 or TiDB 8.1",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sqlite_has_no_server_version_to_check() {
        let db = kxed_plugin_seaorm::sea_orm::Database::connect("sqlite::memory:")
            .await
            .unwrap();
        ensure_floor(&db, SqlDialect::Sqlite).await.unwrap();
    }
}
