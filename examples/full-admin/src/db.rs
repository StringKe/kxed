//! 账户表与店铺表都在一个 SQLite 文件里，由 `Migrator` 建出；认证记录与 session 表由 `FlyAccountPlugin::seaorm` 在 start 时建出。

use crate::shop::entity::{
    category, coupon, customer, order, order_event, order_line, product, setting, sku, stock_move,
};
use kxed::plugins::livecell::fly::seaorm::AccountTables;
use kxed::plugins::livecell::FlyAccountPlugin;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::{EntityTrait, Schema};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::MigrationLock;

pub fn account_tables() -> AccountTables {
    AccountTables::with_prefix("shop_account").expect("valid account table prefix")
}

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = FlyAccountPlugin::migrations(account_tables());
        migrations.push(Box::new(ShopTables));
        migrations
    }
}

pub fn lock() -> MigrationLock {
    MigrationLock::new("full_admin.migrations")
}

struct ShopTables;

impl MigrationName for ShopTables {
    fn name(&self) -> &str {
        "m20261122_000001_shop_tables"
    }
}

async fn create<E: EntityTrait>(manager: &SchemaManager<'_>, entity: E) -> Result<(), DbErr> {
    let schema = Schema::new(manager.get_database_backend());
    manager
        .create_table(schema.create_table_from_entity(entity))
        .await
}

async fn drop<E: EntityTrait>(manager: &SchemaManager<'_>, entity: E) -> Result<(), DbErr> {
    manager
        .drop_table(Table::drop().table(entity).if_exists().to_owned())
        .await
}

/// 建表顺序按外键依赖：被引用的表在前，回滚时倒序删除。
#[async_trait]
impl MigrationTrait for ShopTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        create(manager, category::Entity).await?;
        create(manager, product::Entity).await?;
        create(manager, sku::Entity).await?;
        create(manager, customer::Entity).await?;
        create(manager, order::Entity).await?;
        create(manager, order_line::Entity).await?;
        create(manager, order_event::Entity).await?;
        create(manager, stock_move::Entity).await?;
        create(manager, coupon::Entity).await?;
        create(manager, setting::Entity).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        drop(manager, setting::Entity).await?;
        drop(manager, coupon::Entity).await?;
        drop(manager, stock_move::Entity).await?;
        drop(manager, order_event::Entity).await?;
        drop(manager, order_line::Entity).await?;
        drop(manager, order::Entity).await?;
        drop(manager, customer::Entity).await?;
        drop(manager, sku::Entity).await?;
        drop(manager, product::Entity).await?;
        drop(manager, category::Entity).await
    }
}
