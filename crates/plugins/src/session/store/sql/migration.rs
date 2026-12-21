//! 会话表的 SeaORM 迁移条目：建表迁移与存量中文注释补齐迁移。

use super::schema;
use crate::session::SessionTables;
use sea_orm::{ConnectionTrait, DbErr};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 返回使用默认 `kxed_session_*` 表名的 SeaORM 迁移条目。
pub fn session_migrations() -> Vec<Box<dyn MigrationTrait>> {
    session_migrations_with_tables(SessionTables::default())
}

/// 返回使用自定义 [`SessionTables`] 的 SeaORM 迁移条目。
pub fn session_migrations_with_tables(tables: SessionTables) -> Vec<Box<dyn MigrationTrait>> {
    let tables_name = if tables == SessionTables::default() {
        "m20261221_000001_kxed_session_tables".to_owned()
    } else {
        format!("m20261221_000001_{}", tables.records)
    };
    let comments_name = if tables == SessionTables::default() {
        "m20261221_000002_kxed_session_comments".to_owned()
    } else {
        format!("m20261221_000002_{}_comments", tables.records)
    };
    vec![
        Box::new(SessionTablesMigration {
            tables: tables.clone(),
            migration_name: tables_name,
        }),
        Box::new(SessionCommentsMigration {
            tables,
            migration_name: comments_name,
        }),
    ]
}

struct SessionTablesMigration {
    tables: SessionTables,
    migration_name: String,
}

impl MigrationName for SessionTablesMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for SessionTablesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        schema::migrate_connection(db, &self.tables)
            .await
            .map_err(|error| DbErr::Custom(error.to_string()))
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [&self.tables.leases, &self.tables.records] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

struct SessionCommentsMigration {
    tables: SessionTables,
    migration_name: String,
}

impl MigrationName for SessionCommentsMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for SessionCommentsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        schema::ensure_comments(db, &self.tables)
            .await
            .map_err(|error| DbErr::Custom(error.to_string()))
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
