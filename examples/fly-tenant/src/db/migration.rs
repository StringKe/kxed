use crate::orders::entity as order;
use crate::sessions::entity as session;
use kxed::plugins::seaorm::sea_orm::Schema;
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(OrdersAndSessions)]
    }
}

struct OrdersAndSessions;

impl MigrationName for OrdersAndSessions {
    fn name(&self) -> &str {
        "m20261005_000001_orders_and_sessions"
    }
}

/// 表结构取自实体定义，外键来自实体的 `belongs_to`；实体不表达的复合唯一键与过期索引另建。
#[async_trait]
impl MigrationTrait for OrdersAndSessions {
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
            .await?;
        manager
            .create_table(schema.create_table_from_entity(session::Entity))
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("fly_sessions_expiry")
                    .table(session::Entity)
                    .col(session::Column::ExpiresAt)
                    .to_owned(),
            )
            .await
    }
}
