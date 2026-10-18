use crate::orders::entity as order;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::{DbBackend, Schema};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::MigrationLock;

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = SeaOrmAccountService::migrations();
        migrations.push(Box::new(Orders));
        migrations
    }
}

pub fn lock() -> MigrationLock {
    MigrationLock::new("fly_tenant.migrations")
}

struct Orders;

impl MigrationName for Orders {
    fn name(&self) -> &str {
        "m20261005_000001_orders"
    }
}

/// 表结构取自实体定义，外键来自实体的 `belongs_to`；实体不表达的复合唯一键另建。
/// MySQL 上外键两侧的排序规则必须一致，账户表建成 `utf8mb4_bin`，订单表随之。
#[async_trait]
impl MigrationTrait for Orders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let mut table = Schema::new(backend).create_table_from_entity(order::Entity);
        if backend == DbBackend::MySql {
            table
                .engine("InnoDB")
                .character_set("utf8mb4")
                .collate("utf8mb4_bin");
        }
        manager.create_table(table).await?;
        manager
            .create_index(
                Index::create()
                    .name("fly_orders_tenant_reference")
                    .table(order::Entity)
                    .col(order::Column::TenantId)
                    .col(order::Column::Reference)
                    .unique()
                    .to_owned(),
            )
            .await
    }

    /// `migrate down` 只回滚实现了 `down` 的迁移；订单表连同索引与其中的订单一起删除。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(order::Entity).to_owned())
            .await
    }
}
