use super::{schema, SqlOAuthProviderStore};
use crate::auth::provider::{OAuthProviderError, OAuthProviderTables};
use kxed_core::audit::ActorIdKind;
use sea_orm::{DatabaseConnection, DbErr, Value};
use time::OffsetDateTime;

impl std::fmt::Debug for SqlOAuthProviderStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlOAuthProviderStore")
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlOAuthProviderStore {
    /// 使用默认表名构造 SQL 存储。
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, OAuthProviderTables::default(), ActorIdKind::BigInt)
    }

    /// 使用自定义物理表名与审计操作者 ID 类型构造 SQL 存储。
    pub fn with_tables(
        db: DatabaseConnection,
        tables: OAuthProviderTables,
        actor_id: ActorIdKind,
    ) -> Self {
        Self {
            db,
            tables,
            actor_id,
        }
    }

    /// 返回当前生效的物理表配置。
    pub fn tables(&self) -> &OAuthProviderTables {
        &self.tables
    }

    /// 幂等创建 6 张核心表及增量列/索引（表与列带中文注释、标准 9 审计列、UTC `DATETIME(6)`）。
    pub async fn ensure_schema(&self) -> Result<(), OAuthProviderError> {
        schema::migrate(&self.db, &self.tables, self.actor_id).await
    }
}

pub(crate) fn unavailable(error: DbErr) -> OAuthProviderError {
    OAuthProviderError::storage_unavailable(error.to_string())
}

pub(crate) fn ts_val(unix_secs: i64) -> Value {
    let dt = OffsetDateTime::from_unix_timestamp(unix_secs).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    Value::from(dt)
}

pub(crate) fn opt_ts_val(unix_secs: Option<i64>) -> Value {
    let dt = unix_secs.map(|secs| {
        OffsetDateTime::from_unix_timestamp(secs).unwrap_or(OffsetDateTime::UNIX_EPOCH)
    });
    Value::from(dt)
}

pub(crate) fn row_ts(row: &sea_orm::QueryResult, col: &str) -> Result<i64, OAuthProviderError> {
    let dt: OffsetDateTime = row.try_get("", col).map_err(unavailable)?;
    Ok(dt.unix_timestamp())
}

pub(crate) fn row_opt_ts(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<i64>, OAuthProviderError> {
    let dt: Option<OffsetDateTime> = row.try_get("", col).map_err(unavailable)?;
    Ok(dt.map(|value| value.unix_timestamp()))
}

pub(crate) fn next_snowflake_id() -> i64 {
    kxed_utils::id::next_id_i64()
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
pub(crate) fn create_statements_for_test(
    dialect: crate::seaorm::SqlDialect,
    tables: &OAuthProviderTables,
    actor_id: kxed_core::audit::ActorIdKind,
) -> Vec<String> {
    schema::create_statements(dialect, tables, actor_id)
}
