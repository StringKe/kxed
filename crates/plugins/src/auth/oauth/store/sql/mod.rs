mod ops;
mod schema;

use super::{validate_scope, OAuthIdentityStore, OAuthTables};
use crate::auth::oauth::{OAuthError, OAuthIdentityLink};
use crate::auth::stateful::store::{begin_detached, db_error_cause};
use crate::seaorm::{dialect, SqlDialect};
use kxed_core::auth::BoxFuture;
use sea_orm::sea_query::Alias;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DatabaseTransaction, DbBackend,
    DbErr,
};

#[cfg(test)]
pub(crate) use schema::create_statements as sql_create_statements;
#[cfg(feature = "seaorm-migration")]
pub use schema::{oauth_migrations, oauth_migrations_with_tables};

/// 基于 SQLite、PostgreSQL、MySQL 或 TiDB 的外部身份绑定持久化存储，支持可选多域 `scope` 与外部事务协作。
#[derive(Clone)]
pub struct SqlOAuthIdentityStore {
    database: DatabaseConnection,
    dialect: SqlDialect,
    process_local: bool,
    tables: OAuthTables,
    scope: String,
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
            scope: String::new(),
        })
    }

    /// 为当前存储句柄设置默认 `scope`（空串 `""` 保持单域兼容）。
    pub fn with_scope(mut self, scope: impl Into<String>) -> Result<Self, OAuthError> {
        let scope = scope.into();
        validate_scope(&scope)?;
        self.scope = scope;
        Ok(self)
    }

    /// 派生共享同一数据库连接池与表名、但绑定到指定 `scope` 的视图句柄。
    pub fn scoped(&self, scope: impl Into<String>) -> Result<Self, OAuthError> {
        self.clone().with_scope(scope)
    }

    /// 返回当前句柄绑定的默认 `scope`。
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &OAuthTables {
        &self.tables
    }

    /// 幂等建立或升级默认 `kxed_oauth_identities` 表与唯一索引 `(scope, provider, external_sub)`、查询索引 `(scope, subject)`。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), OAuthError> {
        Self::migrate_with_tables(database, &OAuthTables::default()).await
    }

    /// 幂等建立或升级自定义表名 [`OAuthTables`] 对应的表与索引。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &OAuthTables,
    ) -> Result<(), OAuthError> {
        schema::migrate(database, tables).await
    }

    /// 在外部事务或连接 `conn` 上按当前句柄 `scope` 查找外部身份绑定。
    pub async fn find_by_external_in_tx(
        &self,
        conn: &impl ConnectionTrait,
        provider: &str,
        external_sub: &str,
    ) -> Result<Option<OAuthIdentityLink>, OAuthError> {
        self.find_by_external_in_tx_with_scope(conn, &self.scope, provider, external_sub)
            .await
    }

    /// 在外部事务或连接 `conn` 上按显式 `scope` 查找外部身份绑定。
    pub async fn find_by_external_in_tx_with_scope(
        &self,
        conn: &impl ConnectionTrait,
        scope: &str,
        provider: &str,
        external_sub: &str,
    ) -> Result<Option<OAuthIdentityLink>, OAuthError> {
        ops::find_by_external_on(conn, self.table_alias(), scope, provider, external_sub).await
    }

    /// 在外部事务或连接 `conn` 上按当前句柄 `scope` 列出主体绑定的全部外部身份。
    pub async fn list_by_subject_in_tx(
        &self,
        conn: &impl ConnectionTrait,
        subject: &str,
    ) -> Result<Vec<OAuthIdentityLink>, OAuthError> {
        self.list_by_subject_in_tx_with_scope(conn, &self.scope, subject)
            .await
    }

    /// 在外部事务或连接 `conn` 上按显式 `scope` 列出主体绑定的全部外部身份。
    pub async fn list_by_subject_in_tx_with_scope(
        &self,
        conn: &impl ConnectionTrait,
        scope: &str,
        subject: &str,
    ) -> Result<Vec<OAuthIdentityLink>, OAuthError> {
        ops::list_by_subject_on(conn, self.table_alias(), scope, subject).await
    }

    /// 在外部事务或连接 `conn` 上按当前句柄 `scope` 绑定外部身份（由调用方负责事务提交或回滚）。
    pub async fn link_in_tx(
        &self,
        conn: &impl ConnectionTrait,
        link: OAuthIdentityLink,
    ) -> Result<(), OAuthError> {
        self.link_in_tx_with_scope(conn, &self.scope, link).await
    }

    /// 在外部事务或连接 `conn` 上按显式 `scope` 绑定外部身份（由调用方负责事务提交或回滚）。
    pub async fn link_in_tx_with_scope(
        &self,
        conn: &impl ConnectionTrait,
        scope: &str,
        link: OAuthIdentityLink,
    ) -> Result<(), OAuthError> {
        ops::link_on(conn, self.dialect, self.table_alias(), scope, link).await
    }

    /// 在外部事务或连接 `conn` 上按当前句柄 `scope` 解绑外部身份（含同域防自锁守卫，由调用方提交或回滚）。
    pub async fn unlink_in_tx(
        &self,
        conn: &impl ConnectionTrait,
        subject: &str,
        provider: &str,
        external_sub: &str,
        has_other_login_factor: bool,
    ) -> Result<(), OAuthError> {
        self.unlink_in_tx_with_scope(
            conn,
            &self.scope,
            subject,
            provider,
            external_sub,
            has_other_login_factor,
        )
        .await
    }

    /// 在外部事务或连接 `conn` 上按显式 `scope` 解绑外部身份（含同域防自锁守卫，由调用方提交或回滚）。
    pub async fn unlink_in_tx_with_scope(
        &self,
        conn: &impl ConnectionTrait,
        scope: &str,
        subject: &str,
        provider: &str,
        external_sub: &str,
        has_other_login_factor: bool,
    ) -> Result<(), OAuthError> {
        ops::unlink_on(
            conn,
            self.dialect,
            self.table_alias(),
            ops::UnlinkTarget {
                scope,
                subject,
                provider,
                external_sub,
                has_other_login_factor,
            },
        )
        .await
    }

    fn table_alias(&self) -> Alias {
        Alias::new(&self.tables.identities)
    }

    async fn begin_write(&self) -> Result<DatabaseTransaction, OAuthError> {
        begin_detached(&self.database, ops::oauth_write_options(self.dialect))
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
            self.find_by_external_in_tx(&self.database, provider, external_sub)
                .await
        })
    }

    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move { self.list_by_subject_in_tx(&self.database, subject).await })
    }

    fn link(&self, link: OAuthIdentityLink) -> BoxFuture<'_, Result<(), OAuthError>> {
        Box::pin(async move { self.link_in_scope(&self.scope, link).await })
    }

    fn unlink<'a>(
        &'a self,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            self.unlink_in_scope(
                &self.scope,
                subject,
                provider,
                external_sub,
                has_other_login_factor,
            )
            .await
        })
    }

    fn find_by_external_in_scope<'a>(
        &'a self,
        scope: &'a str,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move {
            self.find_by_external_in_tx_with_scope(&self.database, scope, provider, external_sub)
                .await
        })
    }

    fn list_by_subject_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move {
            self.list_by_subject_in_tx_with_scope(&self.database, scope, subject)
                .await
        })
    }

    fn link_in_scope<'a>(
        &'a self,
        scope: &'a str,
        link: OAuthIdentityLink,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            let transaction = self.begin_write().await?;
            self.link_in_tx_with_scope(&transaction, scope, link)
                .await?;
            transaction.commit().await.map_err(unavailable)
        })
    }

    fn unlink_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            let transaction = self.begin_write().await?;
            self.unlink_in_tx_with_scope(
                &transaction,
                scope,
                subject,
                provider,
                external_sub,
                has_other_login_factor,
            )
            .await?;
            transaction.commit().await.map_err(unavailable)
        })
    }

    fn is_process_local(&self) -> bool {
        self.process_local
    }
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

pub(super) fn unavailable(error: DbErr) -> OAuthError {
    OAuthError::storage_unavailable(db_error_cause(&error))
}
