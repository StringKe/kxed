//! 成员页按租户翻页与账户页按用户名开头搜索要用的索引，在建表之后单独一条迁移，已有的库执行 `migrate up` 就补上。

use super::tables::membership;
use sea_orm::sea_query::Index;
use sea_orm::{ConnectionTrait, DbBackend, DbErr};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

const MEMBERSHIPS: &str = "fly_memberships";
const MEMBERS_BY_TENANT: &str = "idx_fly_memberships_tenant_user";
/// PostgreSQL 在缺省排序规则下，普通 btree 索引不服务 `LIKE 'x%'`，按字节比较的 `varchar_pattern_ops` 才行；
/// 其余后端上用户名列本来就按字节比较，前缀查询用唯一索引。
const USERNAME_PATTERN: &str = "CREATE INDEX IF NOT EXISTS idx_fly_users_username_pattern ON fly_users (username varchar_pattern_ops)";
const DROP_USERNAME_PATTERN: &str = "DROP INDEX IF EXISTS idx_fly_users_username_pattern";

pub(super) struct AccountIndexes;

impl MigrationName for AccountIndexes {
    fn name(&self) -> &str {
        "m20261019_000001_fly_account_indexes"
    }
}

/// MySQL 不支持 `CREATE INDEX IF NOT EXISTS`，先查 `has_index` 再建，重跑不报错。
#[async_trait]
impl MigrationTrait for AccountIndexes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !manager.has_index(MEMBERSHIPS, MEMBERS_BY_TENANT).await? {
            let mut index = Index::create();
            index
                .name(MEMBERS_BY_TENANT)
                .table(membership::Entity)
                .col(membership::Column::TenantId)
                .col(membership::Column::UserId);
            manager.create_index(index).await?;
        }
        let db = manager.get_connection();
        if db.get_database_backend() == DbBackend::Postgres {
            db.execute_unprepared(USERNAME_PATTERN).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if manager.has_index(MEMBERSHIPS, MEMBERS_BY_TENANT).await? {
            let mut index = Index::drop();
            index.name(MEMBERS_BY_TENANT).table(membership::Entity);
            manager.drop_index(index).await?;
        }
        let db = manager.get_connection();
        if db.get_database_backend() == DbBackend::Postgres {
            db.execute_unprepared(DROP_USERNAME_PATTERN).await?;
        }
        Ok(())
    }
}
