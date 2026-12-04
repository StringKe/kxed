use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{AppGrant, AppManifest, PermissionSpec};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, QueryResult, Statement, Value};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use std::time::{SystemTime, UNIX_EPOCH};

/// 已注册子应用清单表名。
pub const IAM_APPS_TABLE: &str = "kxed_mesh_iam_apps";

/// 主体应用授权表名。
pub const IAM_GRANTS_TABLE: &str = "kxed_mesh_iam_grants";

const IAM_GRANTS_USER_INDEX: &str = "idx_kxed_mesh_iam_grants_user";
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 返回 `mesh-iam-sql` 所需的 SeaORM 建表迁移（`kxed_mesh_iam_apps` 与 `kxed_mesh_iam_grants`）。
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
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_GRANTS_TABLE}"))
            .await?;
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {IAM_APPS_TABLE}"))
            .await?;
        Ok(())
    }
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

/// 语句统一使用 `?` 占位符，PostgreSQL 在此自动改写为 `$1, $2, ...`。
pub(crate) fn bind_statement(backend: DbBackend, sql: &str, values: Vec<Value>) -> Statement {
    if backend != DbBackend::Postgres {
        return Statement::from_sql_and_values(backend, sql, values);
    }
    let mut rewritten = String::with_capacity(sql.len() + 16);
    let mut idx = 0_usize;
    for ch in sql.chars() {
        if ch == '?' {
            idx += 1;
            rewritten.push('$');
            rewritten.push_str(&idx.to_string());
        } else {
            rewritten.push(ch);
        }
    }
    Statement::from_sql_and_values(backend, rewritten, values)
}

pub(crate) fn db_err(operation: &'static str) -> impl Fn(DbErr) -> IamError {
    move |error| IamError::storage(format!("{operation}: {error}"))
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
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
        .try_get_by_index::<String>(5)
        .map_err(db_err("decode app roles"))?;
    let perms_raw = row
        .try_get_by_index::<String>(6)
        .map_err(db_err("decode app permissions"))?;
    let roles: Vec<String> = serde_json::from_str(&roles_raw)
        .map_err(|err| IamError::storage(format!("decode roles_json: {err}")))?;
    let permissions: Vec<PermissionSpec> = serde_json::from_str(&perms_raw)
        .map_err(|err| IamError::storage(format!("decode permissions_json: {err}")))?;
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
        roles,
        permissions,
    })
}
