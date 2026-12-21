//! 状态机表的 SeaORM 迁移条目：建表迁移与存量中文注释补齐迁移。

use super::schema;
use crate::state_machine::StateMachineTables;
use sea_orm::{ConnectionTrait, DbErr};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 返回使用默认 `kxed_sm_*` 表名的 SeaORM 迁移条目。
pub fn state_machine_migrations() -> Vec<Box<dyn MigrationTrait>> {
    state_machine_migrations_with_tables(StateMachineTables::default())
}

/// 返回使用自定义 [`StateMachineTables`] 的 SeaORM 迁移条目。
pub fn state_machine_migrations_with_tables(
    tables: StateMachineTables,
) -> Vec<Box<dyn MigrationTrait>> {
    let tables_name = if tables == StateMachineTables::default() {
        "m20261221_000001_kxed_state_machine_tables".to_owned()
    } else {
        format!("m20261221_000001_{}", tables.instances)
    };
    let comments_name = if tables == StateMachineTables::default() {
        "m20261221_000002_kxed_state_machine_comments".to_owned()
    } else {
        format!("m20261221_000002_{}_comments", tables.instances)
    };
    vec![
        Box::new(StateMachineTablesMigration {
            tables: tables.clone(),
            migration_name: tables_name,
        }),
        Box::new(StateMachineCommentsMigration {
            tables,
            migration_name: comments_name,
        }),
    ]
}

struct StateMachineTablesMigration {
    tables: StateMachineTables,
    migration_name: String,
}

impl MigrationName for StateMachineTablesMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for StateMachineTablesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        schema::migrate_connection(db, &self.tables)
            .await
            .map_err(|error| DbErr::Custom(error.to_string()))
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [&self.tables.transitions, &self.tables.instances] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

struct StateMachineCommentsMigration {
    tables: StateMachineTables,
    migration_name: String,
}

impl MigrationName for StateMachineCommentsMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for StateMachineCommentsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        schema::ensure_comments_for_connection(db, &self.tables)
            .await
            .map_err(|error| DbErr::Custom(error.to_string()))
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
