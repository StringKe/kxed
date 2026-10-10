use super::SeaOrmAccountService;
use sea_orm::DbErr;
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

impl SeaOrmAccountService {
    /// 参考实现五张表的迁移。应用把它们并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行，
    /// 例如 `SeaOrmPlugin::new().migrate::<Migrator>(lock)`。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(AccountTables)]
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
