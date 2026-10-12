use super::tables::user;
use super::SeaOrmAccountService;
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::DbErr;
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

impl SeaOrmAccountService {
    /// 参考实现五张表的迁移，后加的列各占一条：已有的库执行 `migrate up` 或服务启动的自动迁移就能跟上。
    /// 应用把它们并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行，例如 `SeaOrmPlugin::new().migrate::<Migrator>(lock)`。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(AccountTables), Box::new(UserDisabledColumn)]
    }
}

struct AccountTables;

impl MigrationName for AccountTables {
    fn name(&self) -> &str {
        "m20261011_000001_fly_account_tables"
    }
}

#[async_trait]
impl MigrationTrait for AccountTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        SeaOrmAccountService::create_tables(manager.get_connection()).await
    }
}

/// 建表迁移只在表不存在时建表：在 `disabled` 列加入之前建出的 `fly_users` 由这一条补上，新库上列已存在，直接跳过。
struct UserDisabledColumn;

impl MigrationName for UserDisabledColumn {
    fn name(&self) -> &str {
        "m20261012_000001_fly_users_disabled"
    }
}

#[async_trait]
impl MigrationTrait for UserDisabledColumn {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_column("fly_users", "disabled").await? {
            return Ok(());
        }
        let mut disabled = ColumnDef::new(user::Column::Disabled);
        disabled.boolean().not_null().default(false);
        let mut alter = Table::alter();
        alter.table(user::Entity).add_column(disabled);
        manager.alter_table(alter).await
    }
}
