//! 成员页按租户翻页、改角色时找管理员行与用户管理页按用户名开头搜索要用的索引，在建表之后单独两条迁移，已有的库执行 `migrate up` 就补上。

use super::tables::membership;
use sea_orm::sea_query::Index;
use sea_orm::{ConnectionTrait, DbBackend, DbErr};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

const MEMBERSHIPS: &str = "fly_memberships";
const MEMBERS_BY_TENANT: &str = "idx_fly_memberships_tenant_user";
/// `update_member` 与 `remove_member` 按 `(tenant_id, role)` 找管理员行，只锁到这些行，不扫这个租户的全部成员。
const MEMBERS_BY_ROLE: &str = "idx_fly_memberships_tenant_role";
/// PostgreSQL 在缺省排序规则下，普通 btree 索引不服务 `LIKE 'x%'`，按字节比较的 `varchar_pattern_ops` 才行；
/// 其余后端上用户名列本来就按字节比较，前缀查询用唯一索引。
const USERNAME_PATTERN: &str = "CREATE INDEX IF NOT EXISTS idx_fly_users_username_pattern ON fly_users (username varchar_pattern_ops)";
const DROP_USERNAME_PATTERN: &str = "DROP INDEX IF EXISTS idx_fly_users_username_pattern";
/// 前缀查询按 `username COLLATE "C"` 比较与排序，这个表达式索引同时给出区间与顺序，取代只服务过滤的 `varchar_pattern_ops` 索引。
const USERNAME_BYTES: &str = r#"CREATE INDEX IF NOT EXISTS idx_fly_users_username_bytes ON fly_users ((username COLLATE "C"))"#;
const DROP_USERNAME_BYTES: &str = "DROP INDEX IF EXISTS idx_fly_users_username_bytes";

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
        create(manager, MEMBERS_BY_TENANT, membership::Column::UserId).await?;
        postgres(manager, USERNAME_PATTERN).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        remove(manager, MEMBERS_BY_TENANT).await?;
        postgres(manager, DROP_USERNAME_PATTERN).await
    }
}

pub(super) struct AccountLookupIndexes;

impl MigrationName for AccountLookupIndexes {
    fn name(&self) -> &str {
        "m20261019_000002_fly_lookup_indexes"
    }
}

#[async_trait]
impl MigrationTrait for AccountLookupIndexes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        create(manager, MEMBERS_BY_ROLE, membership::Column::Role).await?;
        postgres(manager, USERNAME_BYTES).await?;
        postgres(manager, DROP_USERNAME_PATTERN).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        remove(manager, MEMBERS_BY_ROLE).await?;
        postgres(manager, USERNAME_PATTERN).await?;
        postgres(manager, DROP_USERNAME_BYTES).await
    }
}

/// 成员表上以租户 id 开头的两列索引。
async fn create(
    manager: &SchemaManager<'_>,
    name: &str,
    second: membership::Column,
) -> Result<(), DbErr> {
    if manager.has_index(MEMBERSHIPS, name).await? {
        return Ok(());
    }
    let mut index = Index::create();
    index
        .name(name)
        .table(membership::Entity)
        .col(membership::Column::TenantId)
        .col(second);
    manager.create_index(index).await
}

async fn remove(manager: &SchemaManager<'_>, name: &str) -> Result<(), DbErr> {
    if !manager.has_index(MEMBERSHIPS, name).await? {
        return Ok(());
    }
    let mut index = Index::drop();
    index.name(name).table(membership::Entity);
    manager.drop_index(index).await
}

async fn postgres(manager: &SchemaManager<'_>, statement: &str) -> Result<(), DbErr> {
    let db = manager.get_connection();
    if db.get_database_backend() == DbBackend::Postgres {
        db.execute_unprepared(statement).await?;
    }
    Ok(())
}
