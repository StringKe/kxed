use crate::orders::entity as order;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::seaorm::sea_orm::Schema;
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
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
#[async_trait]
impl MigrationTrait for Orders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager
            .create_table(schema.create_table_from_entity(order::Entity))
            .await?;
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
}
