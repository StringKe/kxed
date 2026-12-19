//! 交付制品表的 SeaORM 迁移条目：建表迁移与存量注释补齐迁移。

use super::super::DeliveryTables;
use super::comments::ensure_comments;
use super::schema::ensure_schema_with_dialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};
use crate::seaorm::sea_orm_migration;
use crate::seaorm::SqlDialect;

/// 返回使用默认 `kxed_delivery_*` 表名的 SeaORM 迁移条目。
pub fn delivery_migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    delivery_migrations_with_tables(DeliveryTables::default())
}

/// 返回使用自定义 [`DeliveryTables`] 的 SeaORM 迁移条目。
pub fn delivery_migrations_with_tables(
    tables: DeliveryTables,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    vec![
        Box::new(DeliverySchemaMigration {
            tables: tables.clone(),
        }),
        Box::new(DeliveryCommentsMigration { tables }),
    ]
}

struct DeliveryCommentsMigration {
    tables: DeliveryTables,
}

impl sea_orm_migration::MigrationName for DeliveryCommentsMigration {
    fn name(&self) -> &str {
        "m20261220_000010_kxed_delivery_comments"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for DeliveryCommentsMigration {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let dialect = match conn.get_database_backend() {
            DbBackend::Postgres => SqlDialect::Postgres,
            DbBackend::Sqlite => SqlDialect::Sqlite,
            DbBackend::MySql => {
                let row = conn
                    .query_one_raw(Statement::from_string(
                        DbBackend::MySql,
                        kxed_core::audit::MYSQL_VERSION_QUERY,
                    ))
                    .await?;
                let ver: String = row
                    .and_then(|r| r.try_get("", "version").ok())
                    .unwrap_or_default();
                SqlDialect::from_mysql_version(&ver)
            }
            _ => SqlDialect::Sqlite,
        };
        ensure_comments(conn, dialect, &self.tables).await
    }

    async fn down(&self, _manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

struct DeliverySchemaMigration {
    tables: DeliveryTables,
}

impl sea_orm_migration::MigrationName for DeliverySchemaMigration {
    fn name(&self) -> &str {
        "m20261214_000001_kxed_delivery_tables"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for DeliverySchemaMigration {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        let sql_dialect = match conn.get_database_backend() {
            DbBackend::Postgres => SqlDialect::Postgres,
            DbBackend::Sqlite => SqlDialect::Sqlite,
            DbBackend::MySql => {
                let row = conn
                    .query_one_raw(Statement::from_string(
                        DbBackend::MySql,
                        kxed_core::audit::MYSQL_VERSION_QUERY,
                    ))
                    .await?;
                let ver: String = row
                    .and_then(|r| r.try_get("", "version").ok())
                    .unwrap_or_default();
                SqlDialect::from_mysql_version(&ver)
            }
            _ => SqlDialect::Sqlite,
        };
        ensure_schema_with_dialect(conn, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        for table in [
            &self.tables.blobs,
            &self.tables.revocations,
            &self.tables.packs,
            &self.tables.runtimes,
            &self.tables.bundles,
        ] {
            conn.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
