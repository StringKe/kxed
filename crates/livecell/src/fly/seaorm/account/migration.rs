//! 账户脚手架单条干净建表迁移：一次建齐 5 张表（含 `utf8mb4_bin`、`must_change_password`、`BIGINT NOT NULL PRIMARY KEY` 非自增主键）与全部查询索引。

use super::tables::{
    AccountTables, LoginLimitCol, MembershipCol, RecoveryCodeCol, TenantCol, UserCol,
};
use super::SeaOrmAccountService;
use sea_orm::sea_query::{ColumnDef, Index, Table};
use sea_orm::{ConnectionTrait, DbBackend, DbErr};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

impl SeaOrmAccountService {
    /// 返回账户存储 5 张表与全部索引的单条干净迁移，应用并入自身 `Migrator::migrations()` 或经 `FlyAccountPlugin::seaorm` 自动发布。
    pub fn migrations(tables: AccountTables) -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(AccountSchemaMigration::new(tables))]
    }
}

struct AccountSchemaMigration {
    name: String,
    tables: AccountTables,
}

impl AccountSchemaMigration {
    fn new(tables: AccountTables) -> Self {
        let name = format!("m20261209_000001_account_tables_{}", tables.users);
        Self { name, tables }
    }
}

impl MigrationName for AccountSchemaMigration {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for AccountSchemaMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        create_tables_and_indexes(manager.get_connection(), &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        drop_tables_and_indexes(manager.get_connection(), &self.tables).await
    }
}

fn mysql_options(table: &mut sea_orm::sea_query::TableCreateStatement, backend: DbBackend) {
    if backend == DbBackend::MySql {
        table
            .engine("InnoDB")
            .character_set("utf8mb4")
            .collate("utf8mb4_bin");
    }
}

async fn create_index_portable<C: ConnectionTrait>(
    db: &C,
    table_name: &str,
    index: sea_orm::sea_query::IndexCreateStatement,
) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    if backend == DbBackend::MySql {
        // MySQL 不支持 CREATE INDEX IF NOT EXISTS，先查 information_schema.statistics。
        let idx_name = index.get_index_spec().get_name().unwrap_or_default();
        let exists_sql = format!(
            "SELECT COUNT(*) FROM information_schema.statistics \
             WHERE table_schema = DATABASE() AND table_name = '{table_name}' AND index_name = '{idx_name}'"
        );
        let stmt = sea_orm::Statement::from_string(backend, exists_sql);
        let count = db
            .query_one_raw(stmt)
            .await?
            .and_then(|row| row.try_get_by_index::<i64>(0).ok())
            .unwrap_or(0);
        if count > 0 {
            return Ok(());
        }
        db.execute(&index).await.map(drop)
    } else {
        let mut index = index;
        index.if_not_exists();
        db.execute(&index).await.map(drop)
    }
}

pub(crate) async fn create_tables_and_indexes<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
) -> Result<(), DbErr> {
    let backend = db.get_database_backend();

    // 1. tenants
    let mut tenants = Table::create();
    tenants
        .table(tables.tenants_iden())
        .if_not_exists()
        .col(
            ColumnDef::new(TenantCol::Id)
                .string_len(191)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new(TenantCol::Name).string().not_null());
    mysql_options(&mut tenants, backend);
    db.execute(&tenants).await?;

    // 2. users (BIGINT NOT NULL PRIMARY KEY, auto_increment = false, SnowflakeId)
    let mut users = Table::create();
    users
        .table(tables.users_iden())
        .if_not_exists()
        .col(
            ColumnDef::new(UserCol::Id)
                .big_integer()
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(UserCol::Username)
                .string_len(191)
                .not_null()
                .unique_key(),
        )
        .col(ColumnDef::new(UserCol::DisplayName).string().not_null())
        .col(ColumnDef::new(UserCol::PasswordHash).text().not_null())
        .col(ColumnDef::new(UserCol::Stamp).string().not_null())
        .col(ColumnDef::new(UserCol::Disabled).boolean().not_null())
        .col(
            ColumnDef::new(UserCol::MustChangePassword)
                .boolean()
                .not_null()
                .default(false),
        )
        .col(
            ColumnDef::new(UserCol::ChallengeFailures)
                .big_integer()
                .not_null(),
        )
        .col(
            ColumnDef::new(UserCol::ChallengeWindow)
                .big_integer()
                .not_null(),
        )
        .col(ColumnDef::new(UserCol::TotpSecret).text().null())
        .col(ColumnDef::new(UserCol::TotpPending).text().null())
        .col(
            ColumnDef::new(UserCol::TotpPendingExpires)
                .big_integer()
                .not_null(),
        )
        .col(
            ColumnDef::new(UserCol::TotpLastStep)
                .big_integer()
                .not_null(),
        );
    mysql_options(&mut users, backend);
    db.execute(&users).await?;

    // 3. memberships
    let mut memberships = Table::create();
    memberships
        .table(tables.memberships_iden())
        .if_not_exists()
        .col(
            ColumnDef::new(MembershipCol::UserId)
                .big_integer()
                .not_null(),
        )
        .col(
            ColumnDef::new(MembershipCol::TenantId)
                .string_len(191)
                .not_null(),
        )
        .col(ColumnDef::new(MembershipCol::Role).string().not_null())
        .primary_key(
            Index::create()
                .col(MembershipCol::UserId)
                .col(MembershipCol::TenantId),
        );
    mysql_options(&mut memberships, backend);
    db.execute(&memberships).await?;

    // 4. login_limits
    let mut login_limits = Table::create();
    login_limits
        .table(tables.login_limits_iden())
        .if_not_exists()
        .col(
            ColumnDef::new(LoginLimitCol::Bucket)
                .string_len(191)
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(LoginLimitCol::Failures)
                .big_integer()
                .not_null(),
        )
        .col(
            ColumnDef::new(LoginLimitCol::WindowStart)
                .big_integer()
                .not_null(),
        );
    mysql_options(&mut login_limits, backend);
    db.execute(&login_limits).await?;

    // 5. recovery_codes (BIGINT NOT NULL PRIMARY KEY, auto_increment = false, SnowflakeId)
    let mut recovery_codes = Table::create();
    recovery_codes
        .table(tables.recovery_codes_iden())
        .if_not_exists()
        .col(
            ColumnDef::new(RecoveryCodeCol::Id)
                .big_integer()
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(RecoveryCodeCol::UserId)
                .big_integer()
                .not_null(),
        )
        .col(ColumnDef::new(RecoveryCodeCol::Salt).string().not_null())
        .col(
            ColumnDef::new(RecoveryCodeCol::CodeHash)
                .string()
                .not_null(),
        )
        .col(
            ColumnDef::new(RecoveryCodeCol::Pending)
                .boolean()
                .not_null(),
        );
    mysql_options(&mut recovery_codes, backend);
    db.execute(&recovery_codes).await?;

    // 6. Secondary indexes
    let mut idx_members_tenant = Index::create();
    idx_members_tenant
        .name(tables.members_by_tenant_index())
        .table(tables.memberships_iden())
        .col(MembershipCol::TenantId)
        .col(MembershipCol::UserId);
    create_index_portable(db, &tables.memberships, idx_members_tenant).await?;

    let mut idx_members_role = Index::create();
    idx_members_role
        .name(tables.members_by_role_index())
        .table(tables.memberships_iden())
        .col(MembershipCol::TenantId)
        .col(MembershipCol::Role);
    create_index_portable(db, &tables.memberships, idx_members_role).await?;

    let mut idx_limits_window = Index::create();
    idx_limits_window
        .name(tables.login_limits_window_index())
        .table(tables.login_limits_iden())
        .col(LoginLimitCol::WindowStart);
    create_index_portable(db, &tables.login_limits, idx_limits_window).await?;

    let mut idx_recovery_user = Index::create();
    idx_recovery_user
        .name(tables.recovery_codes_user_index())
        .table(tables.recovery_codes_iden())
        .col(RecoveryCodeCol::UserId);
    create_index_portable(db, &tables.recovery_codes, idx_recovery_user).await?;

    // PostgreSQL 字节序前缀索引
    if backend == DbBackend::Postgres {
        let idx = tables.users_username_bytes_index();
        let sql = format!(
            r#"CREATE INDEX IF NOT EXISTS "{idx}" ON "{}" ((username COLLATE "C"))"#,
            tables.users
        );
        db.execute_unprepared(&sql).await?;
    }

    Ok(())
}

pub(crate) async fn drop_tables_and_indexes<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
) -> Result<(), DbErr> {
    if db.get_database_backend() == DbBackend::Postgres {
        let idx = tables.users_username_bytes_index();
        db.execute_unprepared(&format!(r#"DROP INDEX IF EXISTS "{idx}""#))
            .await?;
    }
    for table in [
        tables.recovery_codes_iden(),
        tables.login_limits_iden(),
        tables.memberships_iden(),
        tables.users_iden(),
        tables.tenants_iden(),
    ] {
        let mut drop = Table::drop();
        drop.table(table).if_exists();
        db.execute(&drop).await?;
    }
    Ok(())
}
