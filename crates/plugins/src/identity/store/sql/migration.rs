//! 统一身份底座跨方言建表执行器与 SeaORM 迁移条目导出。

use super::comments::ensure_comments;
use super::ddl::{create_statements, IdentitySchemaOptions};
use super::error::map_unavailable;
use crate::identity::error::IdentityError;
use crate::identity::store::IdentityTables;
use crate::seaorm::sql::execute_statements;
use crate::seaorm::{dialect, lock_for_ddl_named, SqlDialect};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbErr, SqliteTransactionMode, TransactionOptions,
    TransactionTrait,
};

/// 跨 TiDB / MySQL / PostgreSQL / SQLite 幂等建表与补齐中文注释（PG 下使用 advisory lock 串行建表）。
pub(super) async fn ensure_schema_on(
    db: &DatabaseConnection,
    tables: &IdentityTables,
    opts: &IdentitySchemaOptions,
) -> Result<(), IdentityError> {
    tables.validate()?;
    let sql_dialect = dialect(db).await.map_err(map_unavailable)?;
    if matches!(sql_dialect, SqlDialect::Postgres | SqlDialect::Sqlite) {
        let tx_opts = TransactionOptions {
            sqlite_transaction_mode: (sql_dialect == SqlDialect::Sqlite)
                .then_some(SqliteTransactionMode::Immediate),
            ..Default::default()
        };
        let tx = db
            .begin_with_options(tx_opts)
            .await
            .map_err(map_unavailable)?;
        if sql_dialect == SqlDialect::Postgres {
            let lock_key = format!("identity:{}", tables.users);
            lock_for_ddl_named(&tx, &lock_key)
                .await
                .map_err(map_unavailable)?;
        }
        apply_ddl(&tx, sql_dialect, tables, opts)
            .await
            .map_err(map_unavailable)?;
        tx.commit().await.map_err(map_unavailable)
    } else {
        apply_ddl(db, sql_dialect, tables, opts)
            .await
            .map_err(map_unavailable)
    }
}

pub(super) async fn apply_ddl(
    conn: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &IdentityTables,
    opts: &IdentitySchemaOptions,
) -> Result<(), DbErr> {
    let stmts = create_statements(sql_dialect, tables, opts);
    execute_statements(conn, &stmts).await?;
    ensure_comments(conn, sql_dialect, tables, opts).await
}

/// 返回统一身份底座的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 在同一迁移锁下执行。
#[cfg(feature = "seaorm-migration")]
pub fn identity_migrations(
    tables: IdentityTables,
    opts: IdentitySchemaOptions,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    let migration_name = format!("m20261221_000001_identity_schema_{}", tables.prefix);
    vec![Box::new(IdentitySchemaMigration {
        tables,
        opts,
        migration_name,
    })]
}

#[cfg(feature = "seaorm-migration")]
struct IdentitySchemaMigration {
    tables: IdentityTables,
    opts: IdentitySchemaOptions,
    migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for IdentitySchemaMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for IdentitySchemaMigration {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        apply_ddl(db, sql_dialect, &self.tables, &self.opts).await
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let mut drop_order: Vec<&str> = Vec::with_capacity(9);
        if self.opts.enable_tenancy_tables {
            drop_order.push(&self.tables.tenant_invitations);
            drop_order.push(&self.tables.memberships);
            drop_order.push(&self.tables.tenants);
        }
        if self.opts.enable_merges_table {
            drop_order.push(&self.tables.user_merges);
        }
        if self.opts.enable_auth_events_table {
            drop_order.push(&self.tables.user_auth_events);
        }
        drop_order.push(&self.tables.user_sessions);
        drop_order.push(&self.tables.user_credentials);
        drop_order.push(&self.tables.user_identities);
        drop_order.push(&self.tables.users);
        for table in drop_order {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}
