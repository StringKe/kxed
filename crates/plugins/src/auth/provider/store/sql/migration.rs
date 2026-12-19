// migrations-manual: [oauth_provider].enabled 默认为 false（零开销按需启用），启用 database 后端时 start() 自动幂等建表，显式迁移应用可并入 oauth_provider_migrations()。
use super::schema::ensure_schema;
use crate::auth::provider::OAuthProviderTables;
use crate::seaorm::dialect;
use kxed_core::audit::ActorIdKind;
use sea_orm::{ConnectionTrait, DbErr};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 返回默认表名下 OAuth 2.1 / OIDC 服务端 6 张表的 SeaORM 迁移条目。
pub fn oauth_provider_migrations() -> Vec<Box<dyn MigrationTrait>> {
    oauth_provider_migrations_with_tables(OAuthProviderTables::default(), ActorIdKind::BigInt)
}

/// 返回自定义表名与操作者 ID 类型的 SeaORM 迁移条目。
pub fn oauth_provider_migrations_with_tables(
    tables: OAuthProviderTables,
    actor_id: ActorIdKind,
) -> Vec<Box<dyn MigrationTrait>> {
    let migration_name = format!("m20261216_000001_{}", tables.clients);
    let comments_name = format!("m20261220_000011_{}_comments", tables.clients);
    vec![
        Box::new(OAuthProviderSchemaMigration {
            tables: tables.clone(),
            actor_id,
            migration_name,
        }),
        Box::new(OAuthProviderCommentsMigration {
            tables,
            migration_name: comments_name,
        }),
    ]
}

struct OAuthProviderCommentsMigration {
    tables: OAuthProviderTables,
    migration_name: String,
}

impl MigrationName for OAuthProviderCommentsMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for OAuthProviderCommentsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        super::comments::ensure_comments(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

struct OAuthProviderSchemaMigration {
    tables: OAuthProviderTables,
    actor_id: ActorIdKind,
    migration_name: String,
}

impl MigrationName for OAuthProviderSchemaMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for OAuthProviderSchemaMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_schema(db, sql_dialect, &self.tables, self.actor_id).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        for table in [
            &self.tables.logout_deliveries,
            &self.tables.device_codes,
            &self.tables.consents,
            &self.tables.tokens,
            &self.tables.auth_codes,
            &self.tables.clients,
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
