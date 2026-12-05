use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::schema::{
    bind_statement, db_err, decode_app_row, decode_grant_row, now_ms, IAM_APPS_TABLE,
    IAM_GRANTS_TABLE,
};
use crate::mesh::iam::store::{
    compute_resolved_access, next_version, sql_query, validate_grant, validate_manifest,
    validate_non_empty, GrantFilter, GrantPage, IamStore,
};
use crate::mesh::iam::types::{AppGrant, AppManifest, ResolvedAccess};
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait, Value};
use std::sync::Arc;

/// 基于 SeaORM 的持久化 [`IamStore`]，兼容 SQLite、PostgreSQL 与 MySQL。
#[derive(Clone)]
pub struct SqlIamStore {
    db: Arc<DatabaseConnection>,
}

impl SqlIamStore {
    /// 使用共享数据库连接池构造 SQL 权限存储。
    pub fn new(db: Arc<DatabaseConnection>) -> Self {
        Self { db }
    }

    /// 由值所有权的 [`DatabaseConnection`] 构造 SQL 权限存储。
    pub fn from_connection(db: DatabaseConnection) -> Self {
        Self { db: Arc::new(db) }
    }

    /// 幂等创建 `kxed_mesh_iam_apps` 与 `kxed_mesh_iam_grants` 表及索引（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
    pub async fn migrate(db: &DatabaseConnection) -> Result<(), IamError> {
        let dialect = crate::seaorm::dialect(db)
            .await
            .map_err(db_err("detect dialect"))?;
        for stmt in crate::mesh::iam::store::schema::create_statements(dialect) {
            db.execute_unprepared(&stmt)
                .await
                .map_err(db_err("migrate iam schema"))?;
        }
        Ok(())
    }

    fn backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }

    fn statement(&self, sql: &str, values: Vec<Value>) -> Statement {
        bind_statement(self.backend(), sql, values)
    }

    async fn load_grants(&self, user_id: &str, tenant_id: &str) -> Result<Vec<AppGrant>, IamError> {
        let sql = format!(
            "SELECT user_id, tenant_id, app_slug, role, permissions_json, version \
             FROM {IAM_GRANTS_TABLE} WHERE user_id = ? AND tenant_id = ? ORDER BY app_slug"
        );
        let rows = self
            .db
            .query_all_raw(self.statement(&sql, vec![user_id.into(), tenant_id.into()]))
            .await
            .map_err(db_err("list_user_grants"))?;
        rows.iter().map(decode_grant_row).collect()
    }

    async fn load_apps(&self) -> Result<Vec<AppManifest>, IamError> {
        let sql = format!(
            "SELECT app_slug, display_name, admin_url, description, icon, roles_json, permissions_json \
             FROM {IAM_APPS_TABLE} ORDER BY app_slug"
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_string(self.backend(), sql))
            .await
            .map_err(db_err("list_apps"))?;
        rows.iter().map(decode_app_row).collect()
    }
}

impl IamStore for SqlIamStore {
    fn upsert_grant(&self, mut grant: AppGrant) -> BoxFuture<'_, Result<AppGrant, IamError>> {
        Box::pin(async move {
            validate_grant(&grant)?;
            let perms_json = serde_json::to_string(&grant.permissions)
                .map_err(|err| IamError::storage(format!("encode permissions: {err}")))?;
            let now = now_ms();
            let txn = self
                .db
                .begin()
                .await
                .map_err(db_err("upsert_grant begin"))?;

            let select_sql = format!(
                "SELECT version FROM {IAM_GRANTS_TABLE} \
                 WHERE user_id = ? AND tenant_id = ? AND app_slug = ?"
            );
            let existing = txn
                .query_one_raw(self.statement(
                    &select_sql,
                    vec![
                        grant.user_id.clone().into(),
                        grant.tenant_id.clone().into(),
                        grant.app_slug.clone().into(),
                    ],
                ))
                .await
                .map_err(db_err("upsert_grant select"))?;

            let existing_ver = match existing {
                Some(row) => {
                    let v = row
                        .try_get_by_index::<i64>(0)
                        .map_err(db_err("upsert_grant decode version"))?;
                    Some(u64::try_from(v).unwrap_or(0))
                }
                None => None,
            };
            grant.version = next_version(existing_ver, grant.version);
            let version_i64 = i64::try_from(grant.version).unwrap_or(i64::MAX);

            if existing_ver.is_some() {
                let update_sql = format!(
                    "UPDATE {IAM_GRANTS_TABLE} \
                     SET role = ?, permissions_json = ?, version = ?, updated_at = ? \
                     WHERE user_id = ? AND tenant_id = ? AND app_slug = ?"
                );
                txn.execute_raw(self.statement(
                    &update_sql,
                    vec![
                        grant.role.clone().into(),
                        perms_json.into(),
                        version_i64.into(),
                        now.into(),
                        grant.user_id.clone().into(),
                        grant.tenant_id.clone().into(),
                        grant.app_slug.clone().into(),
                    ],
                ))
                .await
                .map_err(db_err("upsert_grant update"))?;
            } else {
                let insert_sql = format!(
                    "INSERT INTO {IAM_GRANTS_TABLE} \
                     (user_id, tenant_id, app_slug, role, permissions_json, version, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?)"
                );
                txn.execute_raw(self.statement(
                    &insert_sql,
                    vec![
                        grant.user_id.clone().into(),
                        grant.tenant_id.clone().into(),
                        grant.app_slug.clone().into(),
                        grant.role.clone().into(),
                        perms_json.into(),
                        version_i64.into(),
                        now.into(),
                    ],
                ))
                .await
                .map_err(db_err("upsert_grant insert"))?;
            }

            txn.commit().await.map_err(db_err("upsert_grant commit"))?;
            Ok(grant)
        })
    }

    fn revoke_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        let app_slug = app_slug.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("app_slug", &app_slug)?;
            let sql = format!(
                "DELETE FROM {IAM_GRANTS_TABLE} \
                 WHERE user_id = ? AND tenant_id = ? AND app_slug = ?"
            );
            let res = self
                .db
                .execute_raw(self.statement(
                    &sql,
                    vec![user_id.into(), tenant_id.into(), app_slug.into()],
                ))
                .await
                .map_err(db_err("revoke_grant"))?;
            Ok(res.rows_affected() > 0)
        })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            let sql = format!("DELETE FROM {IAM_GRANTS_TABLE} WHERE user_id = ?");
            let res = self
                .db
                .execute_raw(self.statement(&sql, vec![user_id.into()]))
                .await
                .map_err(db_err("revoke_user_all"))?;
            Ok(res.rows_affected())
        })
    }

    fn list_user_grants(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<AppGrant>, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            self.load_grants(&user_id, &tenant_id).await
        })
    }

    fn list_grants(
        &self,
        filter: GrantFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<GrantPage, IamError>> {
        Box::pin(async move { sql_query::list_grants(&self.db, filter, offset, limit).await })
    }

    fn get_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<Option<AppGrant>, IamError>> {
        let (u, t, a) = (user_id.to_owned(), tenant_id.to_owned(), app_slug.to_owned());
        Box::pin(async move { sql_query::get_grant(&self.db, &u, &t, &a).await })
    }

    fn resolve_access(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<ResolvedAccess, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        let app_slug = app_slug.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("app_slug", &app_slug)?;
            let grants = self.load_grants(&user_id, &tenant_id).await?;
            let apps = self.load_apps().await?;
            Ok(compute_resolved_access(
                &user_id, &tenant_id, &app_slug, &grants, &apps,
            ))
        })
    }

    fn register_app(&self, manifest: AppManifest) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            validate_manifest(&manifest)?;
            let roles_json = serde_json::to_string(&manifest.roles)
                .map_err(|err| IamError::storage(format!("encode roles: {err}")))?;
            let perms_json = serde_json::to_string(&manifest.permissions)
                .map_err(|err| IamError::storage(format!("encode permissions: {err}")))?;
            let now = now_ms();
            let txn = self
                .db
                .begin()
                .await
                .map_err(db_err("register_app begin"))?;

            let check_sql = format!("SELECT app_slug FROM {IAM_APPS_TABLE} WHERE app_slug = ?");
            let exists = txn
                .query_one_raw(self.statement(&check_sql, vec![manifest.app_slug.clone().into()]))
                .await
                .map_err(db_err("register_app check"))?
                .is_some();

            if exists {
                let update_sql = format!(
                    "UPDATE {IAM_APPS_TABLE} \
                     SET display_name = ?, admin_url = ?, description = ?, icon = ?, \
                         roles_json = ?, permissions_json = ?, updated_at = ? \
                     WHERE app_slug = ?"
                );
                txn.execute_raw(self.statement(
                    &update_sql,
                    vec![
                        manifest.display_name.into(),
                        manifest.admin_url.into(),
                        manifest.description.into(),
                        manifest.icon.into(),
                        roles_json.into(),
                        perms_json.into(),
                        now.into(),
                        manifest.app_slug.into(),
                    ],
                ))
                .await
                .map_err(db_err("register_app update"))?;
            } else {
                let insert_sql = format!(
                    "INSERT INTO {IAM_APPS_TABLE} \
                     (app_slug, display_name, admin_url, description, icon, roles_json, permissions_json, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
                );
                txn.execute_raw(self.statement(
                    &insert_sql,
                    vec![
                        manifest.app_slug.into(),
                        manifest.display_name.into(),
                        manifest.admin_url.into(),
                        manifest.description.into(),
                        manifest.icon.into(),
                        roles_json.into(),
                        perms_json.into(),
                        now.into(),
                    ],
                ))
                .await
                .map_err(db_err("register_app insert"))?;
            }

            txn.commit().await.map_err(db_err("register_app commit"))?;
            Ok(())
        })
    }

    fn remove_app(&self, app_slug: &str) -> BoxFuture<'_, Result<bool, IamError>> {
        let app_slug = app_slug.to_owned();
        Box::pin(async move { sql_query::remove_app(&self.db, &app_slug).await })
    }

    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>> {
        Box::pin(async move { self.load_apps().await })
    }
}
