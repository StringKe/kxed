use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{AppGrant, AppManifest, PermissionSpec};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr, QueryResult};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 已注册子应用清单表名。
pub const IAM_APPS_TABLE: &str = "kxed_mesh_iam_apps";

/// 主体应用授权表名。
pub const IAM_GRANTS_TABLE: &str = "kxed_mesh_iam_grants";

const IAM_GRANTS_USER_INDEX: &str = "idx_kxed_mesh_iam_grants_user";
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 返回 `mesh-iam-sql` 所需的 SeaORM 建表与增量迁移（`kxed_mesh_iam_apps` 与 `kxed_mesh_iam_grants`）。
pub fn iam_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(IamTables), Box::new(IamAppHierarchy)]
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
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_GRANTS_TABLE}"))
            .await?;
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_APPS_TABLE}"))
            .await?;
        Ok(())
    }
}

struct IamAppHierarchy;

impl MigrationName for IamAppHierarchy {
    fn name(&self) -> &str {
        "m20261206_000002_kxed_mesh_iam_app_hierarchy"
    }
}

#[async_trait]
impl MigrationTrait for IamAppHierarchy {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_hierarchy_columns(db, dialect).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

/// 幂等补齐 `kxed_mesh_iam_apps` 的分类/父级目录/排序列（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
pub(crate) async fn ensure_hierarchy_columns(
    db: &impl ConnectionTrait,
    _dialect: SqlDialect,
) -> Result<(), DbErr> {
    let columns = [
        ("category", "VARCHAR(128) NULL"),
        ("parent", "VARCHAR(128) NULL"),
        ("sort_order", "INTEGER NOT NULL DEFAULT 0"),
    ];
    for (col, spec) in columns {
        let probe = format!("SELECT {col} FROM {IAM_APPS_TABLE} WHERE 1 = 0");
        if db.execute_unprepared(&probe).await.is_err() {
            let alter = format!("ALTER TABLE {IAM_APPS_TABLE} ADD COLUMN {col} {spec}");
            db.execute_unprepared(&alter).await?;
        }
    }
    Ok(())
}

pub(crate) fn create_statements(dialect: SqlDialect) -> Vec<String> {
    let options = if dialect.is_mysql_family() {
        MYSQL_OPTIONS
    } else {
        ""
    };
    let apps = format!(
        "CREATE TABLE IF NOT EXISTS {IAM_APPS_TABLE} (\
         app_slug VARCHAR(128) NOT NULL, \
         display_name VARCHAR(255) NOT NULL, \
         admin_url VARCHAR(1024) NOT NULL, \
         description TEXT, \
         icon VARCHAR(255), \
         roles_json TEXT NOT NULL, \
         permissions_json TEXT NOT NULL, \
         updated_at BIGINT NOT NULL, \
         PRIMARY KEY (app_slug)){options}"
    );
    if dialect.is_mysql_family() {
        let grants = format!(
            "CREATE TABLE IF NOT EXISTS {IAM_GRANTS_TABLE} (\
             user_id VARCHAR(128) NOT NULL, \
             tenant_id VARCHAR(128) NOT NULL, \
             app_slug VARCHAR(128) NOT NULL, \
             role VARCHAR(128) NOT NULL, \
             permissions_json TEXT NOT NULL, \
             version BIGINT NOT NULL, \
             updated_at BIGINT NOT NULL, \
             PRIMARY KEY (user_id, tenant_id, app_slug), \
             INDEX {IAM_GRANTS_USER_INDEX} (user_id)){options}"
        );
        vec![apps, grants]
    } else {
        let grants = format!(
            "CREATE TABLE IF NOT EXISTS {IAM_GRANTS_TABLE} (\
             user_id VARCHAR(128) NOT NULL, \
             tenant_id VARCHAR(128) NOT NULL, \
             app_slug VARCHAR(128) NOT NULL, \
             role VARCHAR(128) NOT NULL, \
             permissions_json TEXT NOT NULL, \
             version BIGINT NOT NULL, \
             updated_at BIGINT NOT NULL, \
             PRIMARY KEY (user_id, tenant_id, app_slug))"
        );
        let idx = format!(
            "CREATE INDEX IF NOT EXISTS {IAM_GRANTS_USER_INDEX} ON {IAM_GRANTS_TABLE} (user_id)"
        );
        vec![apps, grants, idx]
    }
}

pub(crate) use crate::seaorm::sql::statement as bind_statement;
pub(crate) use crate::time::now_unix_ms_i64 as now_ms;

pub(crate) fn db_err(operation: &'static str) -> impl Fn(DbErr) -> IamError {
    move |error| IamError::storage(format!("{operation}: {error}"))
}

pub(crate) fn decode_grant_row(row: &QueryResult) -> Result<AppGrant, IamError> {
    let perms_raw = row
        .try_get_by_index::<String>(4)
        .map_err(db_err("decode grant permissions"))?;
    let permissions: Vec<String> = serde_json::from_str(&perms_raw)
        .map_err(|err| IamError::storage(format!("decode permissions_json: {err}")))?;
    let version_i64 = row
        .try_get_by_index::<i64>(5)
        .map_err(db_err("decode grant version"))?;
    Ok(AppGrant {
        user_id: row
            .try_get_by_index::<String>(0)
            .map_err(db_err("decode grant user_id"))?,
        tenant_id: row
            .try_get_by_index::<String>(1)
            .map_err(db_err("decode grant tenant_id"))?,
        app_slug: row
            .try_get_by_index::<String>(2)
            .map_err(db_err("decode grant app_slug"))?,
        role: row
            .try_get_by_index::<String>(3)
            .map_err(db_err("decode grant role"))?,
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
