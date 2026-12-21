use crate::orders::entity as order;
use crate::orders::lines::entity as line;
use kxed::plugins::livecell::fly::seaorm::AccountTables;
use kxed::plugins::livecell::FlyAccountPlugin;
use kxed::plugins::notify::NotifyStore;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::{DbBackend, EntityTrait, Schema};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::MigrationLock;
use kxed::plugins::settings::SettingsPlugin;

pub fn account_tables() -> AccountTables {
    AccountTables::with_prefix("tenant_account").expect("valid account table prefix")
}

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = NotifyStore::migrations();
        migrations.extend(FlyAccountPlugin::migrations(account_tables()));
        migrations.extend(SettingsPlugin::migrations());
        migrations.push(Box::new(Orders));
        migrations.push(Box::new(OrderLines));
        migrations
    }
}

/// 表按实体建出；MySQL 上与订单表一样取 `utf8mb4_bin`，外键两侧的排序规则一致。
fn table_from<E: EntityTrait>(backend: DbBackend, entity: E) -> TableCreateStatement {
    let mut table = Schema::new(backend).create_table_from_entity(entity);
    if backend == DbBackend::MySql {
        table
            .engine("InnoDB")
            .character_set("utf8mb4")
            .collate("utf8mb4_bin");
    }
    table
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
        let table = table_from(manager.get_database_backend(), order::Entity);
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

struct OrderLines;

impl MigrationName for OrderLines {
    fn name(&self) -> &str {
        "m20261022_000001_order_lines"
    }
}

/// 明细表的外键来自实体的 `belongs_to`，指向订单表与租户表；回滚时先于订单表删除。
#[async_trait]
impl MigrationTrait for OrderLines {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let table = table_from(manager.get_database_backend(), line::Entity);
        manager.create_table(table).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(line::Entity).to_owned())
            .await
    }
}
