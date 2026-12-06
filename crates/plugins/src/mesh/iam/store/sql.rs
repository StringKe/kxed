use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::schema::{create_statements, db_err};
use crate::mesh::iam::store::{
    compute_resolved_access, sql_apps, sql_bindings, sql_roles, validate_non_empty, IamStore,
    RoleFilter, RolePage, UserRoleFilter, UserRolePage,
};
use crate::mesh::iam::types::{AppManifest, DeletedRole, IamRole, ResolvedAccess};
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection};
use std::sync::Arc;

/// 基于 SeaORM 的持久化 [`IamStore`]，兼容 SQLite、PostgreSQL、MySQL 与 TiDB。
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

    /// 幂等创建 `kxed_mesh_iam_apps`、`kxed_mesh_iam_roles` 与 `kxed_mesh_iam_user_roles` 表及索引（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
    pub async fn migrate(db: &DatabaseConnection) -> Result<(), IamError> {
        let dialect = crate::seaorm::dialect(db)
            .await
            .map_err(db_err("detect dialect"))?;
        for stmt in create_statements(dialect) {
            db.execute_unprepared(&stmt)
                .await
                .map_err(db_err("migrate iam schema"))?;
        }
        Ok(())
    }
}

impl IamStore for SqlIamStore {
    fn upsert_role(&self, role: IamRole) -> BoxFuture<'_, Result<IamRole, IamError>> {
        Box::pin(async move { sql_roles::upsert_role(&self.db, role).await })
    }

    fn get_role(&self, role_id: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move { sql_roles::get_role(&self.db, &role_id).await })
    }

    fn get_role_by_slug(&self, slug: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>> {
        let slug = slug.to_owned();
        Box::pin(async move { sql_roles::get_role_by_slug(&self.db, &slug).await })
    }

    fn list_roles(
        &self,
        filter: RoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<RolePage, IamError>> {
        Box::pin(async move { sql_roles::list_roles(&self.db, filter, offset, limit).await })
    }

    fn delete_role(&self, role_id: &str) -> BoxFuture<'_, Result<DeletedRole, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move { sql_roles::delete_role(&self.db, &role_id).await })
    }

    fn assign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let (u, t, r) = (user_id.to_owned(), tenant_id.to_owned(), role_id.to_owned());
        Box::pin(async move { sql_bindings::assign_role(&self.db, &u, &t, &r).await })
    }

    fn unassign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let (u, t, r) = (user_id.to_owned(), tenant_id.to_owned(), role_id.to_owned());
        Box::pin(async move { sql_bindings::unassign_role(&self.db, &u, &t, &r).await })
    }

    fn set_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_ids: &[String],
    ) -> BoxFuture<'_, Result<Vec<String>, IamError>> {
        let (u, t, ids) = (user_id.to_owned(), tenant_id.to_owned(), role_ids.to_vec());
        Box::pin(async move { sql_bindings::set_user_roles(&self.db, &u, &t, &ids).await })
    }

    fn list_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<IamRole>, IamError>> {
        let (u, t) = (user_id.to_owned(), tenant_id.to_owned());
        Box::pin(async move { sql_bindings::list_user_roles(&self.db, &u, &t).await })
    }

    fn list_user_role_bindings(
        &self,
        filter: UserRoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<UserRolePage, IamError>> {
        Box::pin(async move {
            sql_bindings::list_user_role_bindings(&self.db, filter, offset, limit).await
        })
    }

    fn list_role_assignees(
        &self,
        role_id: &str,
    ) -> BoxFuture<'_, Result<Vec<(String, String)>, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move { sql_bindings::list_role_assignees(&self.db, &role_id).await })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move { sql_bindings::revoke_user_all(&self.db, &user_id).await })
    }

    fn resolve_access(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<ResolvedAccess, IamError>> {
        let (u, t, a) = (
            user_id.to_owned(),
            tenant_id.to_owned(),
            app_slug.to_owned(),
        );
        Box::pin(async move {
            validate_non_empty("user_id", &u)?;
            validate_non_empty("tenant_id", &t)?;
            validate_non_empty("app_slug", &a)?;
            let roles = sql_bindings::list_user_roles(&self.db, &u, &t).await?;
            let apps = sql_apps::load_apps(&self.db).await?;
            Ok(compute_resolved_access(&u, &t, &a, &roles, &apps))
        })
    }

    fn register_app(&self, manifest: AppManifest) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move { sql_apps::register_app(&self.db, manifest).await })
    }

    fn remove_app(&self, app_slug: &str) -> BoxFuture<'_, Result<bool, IamError>> {
        let app_slug = app_slug.to_owned();
        Box::pin(async move { sql_apps::remove_app(&self.db, &app_slug).await })
    }

    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>> {
        Box::pin(async move { sql_apps::load_apps(&self.db).await })
    }
}
