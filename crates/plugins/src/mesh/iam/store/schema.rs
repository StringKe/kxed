use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{AppManifest, IamRole, PermissionSpec};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr, QueryResult};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 已注册子应用清单表名。
pub const IAM_APPS_TABLE: &str = "kxed_mesh_iam_apps";

/// 一等角色实体表名。
pub const IAM_ROLES_TABLE: &str = "kxed_mesh_iam_roles";

/// 用户与角色多对多绑定表名。
pub const IAM_USER_ROLES_TABLE: &str = "kxed_mesh_iam_user_roles";

const IAM_ROLES_SLUG_UNIQUE: &str = "ux_kxed_mesh_iam_roles_slug";
const IAM_USER_ROLES_ROLE_INDEX: &str = "idx_kxed_mesh_iam_user_roles_role";
const IAM_USER_ROLES_USER_INDEX: &str = "idx_kxed_mesh_iam_user_roles_user";
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 返回 `mesh-iam-sql` 所需的 SeaORM 建表迁移（`kxed_mesh_iam_apps`、`kxed_mesh_iam_roles` 与 `kxed_mesh_iam_user_roles`）。
pub fn iam_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(IamTables)]
}

struct IamTables;

impl MigrationName for IamTables {
    fn name(&self) -> &str {
        "m20261204_000001_kxed_mesh_iam"
    }
}

#[async_trait]
impl MigrationTrait for IamTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        for stmt in create_statements(dialect) {
            db.execute_unprepared(&stmt).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_USER_ROLES_TABLE}"))
            .await?;
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_ROLES_TABLE}"))
            .await?;
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_APPS_TABLE}"))
            .await?;
        Ok(())
    }
}

pub(crate) fn create_statements(dialect: SqlDialect) -> Vec<String> {
    let mut stmts = app_create_statements(dialect);
    stmts.extend(rbac_create_statements(dialect));
    stmts
}

fn app_create_statements(dialect: SqlDialect) -> Vec<String> {
    let options = if dialect.is_mysql_family() {
        MYSQL_OPTIONS
    } else {
        ""
    };
    vec![format!(
        "CREATE TABLE IF NOT EXISTS {IAM_APPS_TABLE} (\
         app_slug VARCHAR(128) NOT NULL, \
         display_name VARCHAR(255) NOT NULL, \
         admin_url VARCHAR(1024) NOT NULL, \
         description TEXT, \
         icon VARCHAR(255), \
         category VARCHAR(128) NULL, \
         parent VARCHAR(128) NULL, \
         sort_order INTEGER NOT NULL DEFAULT 0, \
         roles_json TEXT NOT NULL, \
         permissions_json TEXT NOT NULL, \
         updated_at BIGINT NOT NULL, \
         PRIMARY KEY (app_slug)){options}"
    )]
}

fn rbac_create_statements(dialect: SqlDialect) -> Vec<String> {
    if dialect.is_mysql_family() {
        let roles = format!(
            "CREATE TABLE IF NOT EXISTS {IAM_ROLES_TABLE} (\
             id VARCHAR(128) NOT NULL, \
             slug VARCHAR(128) NOT NULL, \
             name VARCHAR(255) NOT NULL, \
             description TEXT, \
             is_super_admin INTEGER NOT NULL DEFAULT 0, \
             permissions_json TEXT NOT NULL, \
             version BIGINT NOT NULL, \
             updated_at BIGINT NOT NULL, \
             PRIMARY KEY (id), \
             UNIQUE KEY {IAM_ROLES_SLUG_UNIQUE} (slug)){MYSQL_OPTIONS}"
        );
        let user_roles = format!(
            "CREATE TABLE IF NOT EXISTS {IAM_USER_ROLES_TABLE} (\
             user_id VARCHAR(128) NOT NULL, \
             tenant_id VARCHAR(128) NOT NULL, \
             role_id VARCHAR(128) NOT NULL, \
             created_at BIGINT NOT NULL, \
             PRIMARY KEY (user_id, tenant_id, role_id), \
             INDEX {IAM_USER_ROLES_ROLE_INDEX} (role_id), \
             INDEX {IAM_USER_ROLES_USER_INDEX} (user_id)){MYSQL_OPTIONS}"
        );
        vec![roles, user_roles]
    } else {
        let roles = format!(
            "CREATE TABLE IF NOT EXISTS {IAM_ROLES_TABLE} (\
             id VARCHAR(128) NOT NULL, \
             slug VARCHAR(128) NOT NULL, \
             name VARCHAR(255) NOT NULL, \
             description TEXT, \
             is_super_admin INTEGER NOT NULL DEFAULT 0, \
             permissions_json TEXT NOT NULL, \
             version BIGINT NOT NULL, \
             updated_at BIGINT NOT NULL, \
             PRIMARY KEY (id))"
        );
        let roles_slug_idx = format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {IAM_ROLES_SLUG_UNIQUE} ON {IAM_ROLES_TABLE} (slug)"
        );
        let user_roles = format!(
            "CREATE TABLE IF NOT EXISTS {IAM_USER_ROLES_TABLE} (\
             user_id VARCHAR(128) NOT NULL, \
             tenant_id VARCHAR(128) NOT NULL, \
             role_id VARCHAR(128) NOT NULL, \
             created_at BIGINT NOT NULL, \
             PRIMARY KEY (user_id, tenant_id, role_id))"
        );
        let role_idx = format!(
            "CREATE INDEX IF NOT EXISTS {IAM_USER_ROLES_ROLE_INDEX} ON {IAM_USER_ROLES_TABLE} (role_id)"
        );
        let user_idx = format!(
            "CREATE INDEX IF NOT EXISTS {IAM_USER_ROLES_USER_INDEX} ON {IAM_USER_ROLES_TABLE} (user_id)"
        );
        vec![roles, roles_slug_idx, user_roles, role_idx, user_idx]
    }
}

pub(crate) use crate::seaorm::sql::statement as bind_statement;
pub(crate) use crate::time::now_unix_ms_i64 as now_ms;

pub(crate) fn db_err(operation: &'static str) -> impl Fn(DbErr) -> IamError {
    move |error| IamError::storage(format!("{operation}: {error}"))
}

pub(crate) fn decode_role_row(row: &QueryResult) -> Result<IamRole, IamError> {
    let super_i64 = row
        .try_get_by_index::<i32>(4)
        .map(i64::from)
        .or_else(|_| row.try_get_by_index::<i64>(4))
        .map_err(db_err("decode role is_super_admin"))?;
    let perms_raw = row
        .try_get_by_index::<String>(5)
        .map_err(db_err("decode role permissions"))?;
    let permissions: Vec<String> = serde_json::from_str(&perms_raw)
        .map_err(|err| IamError::storage(format!("decode role permissions_json: {err}")))?;
    let version_i64 = row
        .try_get_by_index::<i64>(6)
        .map_err(db_err("decode role version"))?;
    Ok(IamRole {
        id: row
            .try_get_by_index::<String>(0)
            .map_err(db_err("decode role id"))?,
        slug: row
            .try_get_by_index::<String>(1)
            .map_err(db_err("decode role slug"))?,
        name: row
            .try_get_by_index::<String>(2)
            .map_err(db_err("decode role name"))?,
        description: row
            .try_get_by_index::<Option<String>>(3)
            .map_err(db_err("decode role description"))?,
        is_super_admin: super_i64 != 0,
        permissions,
        version: u64::try_from(version_i64).unwrap_or(0),
    })
}

pub(crate) fn decode_app_row(row: &QueryResult) -> Result<AppManifest, IamError> {
    let roles_raw = row
        .try_get_by_index::<String>(8)
        .map_err(db_err("decode app roles"))?;
    let perms_raw = row
        .try_get_by_index::<String>(9)
        .map_err(db_err("decode app permissions"))?;
    let roles: Vec<String> = serde_json::from_str(&roles_raw)
        .map_err(|err| IamError::storage(format!("decode roles_json: {err}")))?;
    let permissions: Vec<PermissionSpec> = serde_json::from_str(&perms_raw)
        .map_err(|err| IamError::storage(format!("decode permissions_json: {err}")))?;
    let sort_order = row
        .try_get_by_index::<i32>(7)
        .or_else(|_| {
            row.try_get_by_index::<i64>(7)
                .map(|v| i32::try_from(v).unwrap_or(0))
        })
        .map_err(db_err("decode sort_order"))?;
    Ok(AppManifest {
        app_slug: row
            .try_get_by_index::<String>(0)
            .map_err(db_err("decode app_slug"))?,
        display_name: row
            .try_get_by_index::<String>(1)
            .map_err(db_err("decode display_name"))?,
        admin_url: row
            .try_get_by_index::<String>(2)
            .map_err(db_err("decode admin_url"))?,
        description: row
            .try_get_by_index::<Option<String>>(3)
            .map_err(db_err("decode description"))?,
        icon: row
            .try_get_by_index::<Option<String>>(4)
            .map_err(db_err("decode icon"))?,
        category: row
            .try_get_by_index::<Option<String>>(5)
            .map_err(db_err("decode category"))?,
        parent: row
            .try_get_by_index::<Option<String>>(6)
            .map_err(db_err("decode parent"))?,
        sort_order,
        roles,
        permissions,
    })
}
