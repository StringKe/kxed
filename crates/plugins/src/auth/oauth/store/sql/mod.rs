mod schema;

use super::{
    validate_external_key, validate_link, validate_subject, OAuthIdentityStore, OAuthTables,
};
use crate::auth::oauth::{OAuthError, OAuthIdentityLink};
use crate::auth::stateful::store::{begin_detached, db_error_cause};
use crate::seaorm::{dialect, ErrorCause, SqlDialect};
use kxed_core::auth::BoxFuture;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, LockType, Order, Query};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DatabaseTransaction, DbBackend,
    DbErr, QueryResult, SqliteTransactionMode, TransactionOptions,
};

#[cfg(test)]
pub(crate) use schema::create_statements as sql_create_statements;
#[cfg(feature = "seaorm-migration")]
pub use schema::{oauth_migrations, oauth_migrations_with_tables};

/// 基于 SQLite、PostgreSQL、MySQL 或 TiDB 的外部身份绑定持久化存储。
#[derive(Clone)]
pub struct SqlOAuthIdentityStore {
    database: DatabaseConnection,
    dialect: SqlDialect,
    process_local: bool,
    tables: OAuthTables,
}

impl SqlOAuthIdentityStore {
    /// 基于已有数据库连接构造默认表名（`kxed_oauth_identities`）存储句柄；MySQL 协议连接会探测一次版本以区分 MySQL 与 TiDB。
    pub async fn new(database: DatabaseConnection) -> Result<Self, OAuthError> {
        Self::new_with_tables(database, OAuthTables::default()).await
    }

    /// 基于已有数据库连接与自定义表名配置构造存储句柄。
    pub async fn new_with_tables(
        database: DatabaseConnection,
        tables: OAuthTables,
    ) -> Result<Self, OAuthError> {
        tables.validate()?;
        if matches!(database.inner, DatabaseConnectionType::Disconnected) {
            return Err(OAuthError::storage_unavailable(
                "database connection is disconnected",
            ));
        }
        let sql_dialect = dialect(&database).await.map_err(unavailable)?;
        let process_local = is_in_memory_sqlite(&database).await?;
        Ok(Self {
            database,
            dialect: sql_dialect,
            process_local,
            tables,
        })
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &OAuthTables {
        &self.tables
    }

    /// 幂等建立默认 `kxed_oauth_identities` 表与唯一索引 `(provider, external_sub)`、查询索引 `(subject)`。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), OAuthError> {
        Self::migrate_with_tables(database, &OAuthTables::default()).await
    }

    /// 幂等建立自定义表名 [`OAuthTables`] 对应的表与索引。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &OAuthTables,
    ) -> Result<(), OAuthError> {
        schema::migrate(database, tables).await
    }

    fn table_alias(&self) -> Alias {
        Alias::new(&self.tables.identities)
    }

    async fn begin_write(&self) -> Result<DatabaseTransaction, OAuthError> {
        begin_detached(&self.database, oauth_write_options(self.dialect))
            .await
            .map_err(|error| OAuthError::storage_unavailable(error.to_string()))
    }
}

impl OAuthIdentityStore for SqlOAuthIdentityStore {
    fn find_by_external<'a>(
        &'a self,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move {
            validate_external_key(provider, external_sub)?;
            let query = Query::select()
                .from(self.table_alias())
                .columns([
                    "subject",
                    "provider",
                    "external_sub",
                    "email",
                    "email_verified",
                    "profile",
                    "linked_at",
                ])
                .and_where(Expr::col("provider").eq(provider))
                .and_where(Expr::col("external_sub").eq(external_sub))
                .to_owned();
            let row = self.database.query_one(&query).await.map_err(unavailable)?;
            row.map(decode_link).transpose()
        })
    }

    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move {
            validate_subject(subject)?;
            let query = Query::select()
                .from(self.table_alias())
                .columns([
                    "subject",
                    "provider",
                    "external_sub",
                    "email",
                    "email_verified",
                    "profile",
                    "linked_at",
                ])
                .and_where(Expr::col("subject").eq(subject))
                .order_by("linked_at", Order::Asc)
                .order_by("provider", Order::Asc)
                .order_by("external_sub", Order::Asc)
                .to_owned();
            let rows = self.database.query_all(&query).await.map_err(unavailable)?;
            rows.into_iter().map(decode_link).collect()
        })
    }

    fn link(&self, link: OAuthIdentityLink) -> BoxFuture<'_, Result<(), OAuthError>> {
        Box::pin(async move {
            let profile_json = validate_link(&link)?;
            let verified_flag: i16 = i16::from(link.email_verified);
            let table = self.table_alias();
            let transaction = self.begin_write().await?;
            let mut select = Query::select()
                .from(table.clone())
                .column("subject")
                .and_where(Expr::col("provider").eq(link.provider.as_str()))
                .and_where(Expr::col("external_sub").eq(link.external_sub.as_str()))
                .to_owned();
            if self.dialect != SqlDialect::Sqlite {
                select.lock(LockType::Update);
            }
            if let Some(existing) = transaction.query_one(&select).await.map_err(unavailable)? {
                let owner: String = existing.try_get("", "subject").map_err(unavailable)?;
                if owner != link.subject {
                    return Err(OAuthError::AlreadyLinked);
                }
                let update = Query::update()
                    .table(table)
                    .value("email", link.email)
                    .value("email_verified", verified_flag)
                    .value("profile", profile_json)
                    .value("linked_at", link.linked_at)
                    .and_where(Expr::col("provider").eq(link.provider.as_str()))
                    .and_where(Expr::col("external_sub").eq(link.external_sub.as_str()))
                    .and_where(Expr::col("subject").eq(link.subject.as_str()))
                    .to_owned();
                transaction.execute(&update).await.map_err(unavailable)?;
                return transaction.commit().await.map_err(unavailable);
            }
            let insert = Query::insert()
                .into_table(table)
                .columns([
                    "id",
                    "provider",
                    "external_sub",
                    "subject",
                    "email",
                    "email_verified",
                    "profile",
                    "linked_at",
                ])
                .values_panic([
                    kxed_utils::id::next_id_i64().into(),
                    link.provider.into(),
                    link.external_sub.into(),
                    link.subject.into(),
                    link.email.into(),
                    verified_flag.into(),
                    profile_json.into(),
                    link.linked_at.into(),
                ])
                .to_owned();
            if let Err(error) = transaction.execute(&insert).await {
                if is_unique_violation(&error) {
                    return Err(OAuthError::AlreadyLinked);
                }
                return Err(unavailable(error));
            }
            transaction.commit().await.map_err(unavailable)
        })
    }

    fn unlink<'a>(
        &'a self,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            validate_subject(subject)?;
            validate_external_key(provider, external_sub)?;
            let table = self.table_alias();
            let transaction = self.begin_write().await?;
            // 事务内锁定该主体全部绑定行，避免并发解绑绕过最后登录因子防自锁检查。
            let mut select = Query::select()
                .from(table.clone())
                .columns(["provider", "external_sub"])
                .and_where(Expr::col("subject").eq(subject))
                .to_owned();
            if self.dialect != SqlDialect::Sqlite {
                select.lock(LockType::Update);
            }
            let rows = transaction.query_all(&select).await.map_err(unavailable)?;
            let mut found = false;
            for row in &rows {
                let row_provider: String = row.try_get("", "provider").map_err(unavailable)?;
                let row_external_sub: String =
                    row.try_get("", "external_sub").map_err(unavailable)?;
                if row_provider == provider && row_external_sub == external_sub {
                    found = true;
                }
            }
            if !found {
                return Err(OAuthError::NotFound);
            }
            if !has_other_login_factor && rows.len() <= 1 {
                return Err(OAuthError::LastLoginFactor);
            }
            let delete = Query::delete()
                .from_table(table)
                .and_where(Expr::col("subject").eq(subject))
                .and_where(Expr::col("provider").eq(provider))
                .and_where(Expr::col("external_sub").eq(external_sub))
                .to_owned();
            transaction.execute(&delete).await.map_err(unavailable)?;
            transaction.commit().await.map_err(unavailable)
        })
    }

    fn is_process_local(&self) -> bool {
        self.process_local
    }
}

fn decode_link(row: QueryResult) -> Result<OAuthIdentityLink, OAuthError> {
    let profile_text: String = row.try_get("", "profile").map_err(unavailable)?;
    let profile = serde_json::from_str(&profile_text).map_err(|_| {
        OAuthError::storage_unavailable("stored OAuth identity profile is not valid JSON")
    })?;
    let verified_flag: i16 = row.try_get("", "email_verified").map_err(unavailable)?;
    Ok(OAuthIdentityLink {
        subject: row.try_get("", "subject").map_err(unavailable)?,
        provider: row.try_get("", "provider").map_err(unavailable)?,
        external_sub: row.try_get("", "external_sub").map_err(unavailable)?,
        email: row.try_get("", "email").map_err(unavailable)?,
        email_verified: verified_flag != 0,
        profile,
        linked_at: row.try_get("", "linked_at").map_err(unavailable)?,
    })
}

async fn is_in_memory_sqlite(database: &DatabaseConnection) -> Result<bool, OAuthError> {
    if database.get_database_backend() != DbBackend::Sqlite {
        return Ok(false);
    }
    let identity = kxed_core::database::database_identity(database)
        .await
        .map_err(unavailable)?;
    Ok(identity.is_none())
}

fn is_unique_violation(error: &DbErr) -> bool {
    let cause = ErrorCause::of(error);
    matches!(
        cause.code.as_deref(),
        Some("23505" | "23000" | "2067" | "1555")
    )
}

pub(super) fn unavailable(error: DbErr) -> OAuthError {
    OAuthError::storage_unavailable(db_error_cause(&error))
}

/// MySQL/TiDB 不发送 `SET TRANSACTION ISOLATION LEVEL`（`link`/`unlink` 已用 `SELECT ... FOR UPDATE` 当前读）。
fn oauth_write_options(dialect: SqlDialect) -> TransactionOptions {
    match dialect {
        SqlDialect::Sqlite => TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        },
        SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Postgres => {
            TransactionOptions::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::oauth_write_options;
    use kxed_core::audit::SqlDialect;

    #[test]
    fn mysql_and_tidb_oauth_writes_never_set_transaction_isolation() {
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let options = oauth_write_options(dialect);
            assert_eq!(options.isolation_level, None, "{dialect:?}");
            assert_eq!(options.access_mode, None, "{dialect:?}");
        }
    }
}
