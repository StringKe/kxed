use super::unavailable;
use crate::auth::oauth::OAuthError;
use crate::auth::oauth::store::{
    MAX_EMAIL_BYTES, MAX_EXTERNAL_SUB_BYTES, MAX_PROVIDER_BYTES, MAX_SCOPE_BYTES,
    MAX_SUBJECT_BYTES, OAuthTables,
};
use crate::auth::stateful::store::begin_detached;
use crate::seaorm::sql::indexes::{self, Index};
use crate::seaorm::{SqlDialect, dialect, lock_for_ddl_named};
#[cfg(feature = "seaorm-migration")]
use sea_orm::TransactionTrait;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionOptions};

mod comments;
#[cfg(feature = "seaorm-migration")]
use comments::OAuthIdentitiesComments;
use comments::{IDENTITIES_TABLE_COMMENT, ensure_comments};
mod scope;
use scope::{ScopeIndex, scope_indexes};

/// 结构完整时只读探测目录跳过 DDL；PostgreSQL 下使用 advisory lock 串行建表或升级旧表 `scope` 列避免争锁。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &OAuthTables,
) -> Result<(), OAuthError> {
    tables.validate()?;
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    if crate::seaorm::schema_current(database, &[probe(tables, sql_dialect)], &[] as &[&str])
        .await
        .map_err(unavailable)?
        && scope_indexes(database, tables).await.map_err(unavailable)? == [ScopeIndex::Current; 2]
    {
        ensure_comments(database, sql_dialect, tables)
            .await
            .map_err(unavailable)?;
        return Ok(());
    }
    if matches!(sql_dialect, SqlDialect::Postgres | SqlDialect::Sqlite) {
        let options = TransactionOptions {
            sqlite_transaction_mode: (sql_dialect == SqlDialect::Sqlite)
                .then_some(sea_orm::SqliteTransactionMode::Immediate),
            ..Default::default()
        };
        let transaction = begin_detached(database, options)
            .await
            .map_err(|error| OAuthError::storage_unavailable(error.to_string()))?;
        if sql_dialect == SqlDialect::Postgres {
            let lock_key = format!("auth_oauth:{}", tables.identities);
            lock_for_ddl_named(&transaction, &lock_key)
                .await
                .map_err(unavailable)?;
        }
        ensure_schema(&transaction, sql_dialect, tables)
            .await
            .map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    } else {
        ensure_schema(database, sql_dialect, tables)
            .await
            .map_err(unavailable)?;
        ensure_comments(database, sql_dialect, tables)
            .await
            .map_err(unavailable)
    }
}

fn specs(tables: &OAuthTables) -> [Index<'_>; 2] {
    let mut external = Index::new(
        &tables.identities,
        tables.external_index(),
        "scope, provider, external_sub",
    );
    external.unique = true;
    [
        external.with_comment("同一作用域与外部提供方下的外部账号只绑定一次本地主体"),
        Index::new(&tables.identities, tables.subject_index(), "scope, subject")
            .with_comment("按作用域与本地主体查询其外部账号绑定"),
    ]
}

pub(crate) fn create_statements(sql_dialect: SqlDialect, tables: &OAuthTables) -> Vec<String> {
    let table = &tables.identities;
    let mysql = sql_dialect.is_mysql_family();
    let (id_column, options) = crate::seaorm::sql::snowflake_pk(sql_dialect);
    let c = |text: &str| crate::seaorm::sql::comments::column_comment(sql_dialect, text);
    let id_column = format!("{id_column}{}", c("雪花主键，身份绑定记录内部身份"));
    let indexes = specs(tables);
    let inline_indexes: String = indexes
        .iter()
        .filter(|_| mysql)
        .map(Index::inline)
        .collect();
    let table_suffix =
        crate::seaorm::sql::comments::table_comment(sql_dialect, IDENTITIES_TABLE_COMMENT);
    let mut statements = vec![format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
            {id_column}, \
            scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL DEFAULT ''{c_scope}, \
            provider VARCHAR({MAX_PROVIDER_BYTES}) NOT NULL{c_provider}, \
            external_sub VARCHAR({MAX_EXTERNAL_SUB_BYTES}) NOT NULL{c_external_sub}, \
            subject VARCHAR({MAX_SUBJECT_BYTES}) NOT NULL{c_subject}, \
            email VARCHAR({MAX_EMAIL_BYTES}) NULL{c_email}, \
            email_verified SMALLINT NOT NULL DEFAULT 0{c_verified}, \
            profile TEXT NOT NULL{c_profile}, \
            linked_at BIGINT NOT NULL{c_linked}\
            {inline_indexes}\
        ){options}{table_suffix}",
        c_scope = c("身份所属作用域，空字符串表示全局"),
        c_provider = c("外部 OAuth 提供方名称"),
        c_external_sub = c("外部提供方返回的用户唯一标识"),
        c_subject = c("绑定的本地账户主体标识"),
        c_email = c("外部账号邮箱，NULL 表示未提供"),
        c_verified = c("外部邮箱是否已验证，1 已验证 0 未验证"),
        c_profile = c("外部账号资料 JSON"),
        c_linked = c("绑定创建时刻，Unix 秒 UTC"),
    )];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
    }
    statements
}

async fn ensure_schema(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    let ddl = create_statements(sql_dialect, tables);
    let create_table = if sql_dialect == SqlDialect::Sqlite {
        ddl[0].replacen(
            "CREATE TABLE IF NOT EXISTS ",
            "CREATE TABLE IF NOT EXISTS main.",
            1,
        )
    } else {
        ddl[0].clone()
    };
    connection.execute_unprepared(&create_table).await?;
    ensure_scope_column_and_indexes(connection, sql_dialect, tables).await
}

/// 存量旧表（缺 `scope` 列）幂等升级：追加 `scope VARCHAR(128) NOT NULL DEFAULT ''` 并重建复合索引。
async fn ensure_scope_column_and_indexes(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    let table = &tables.identities;
    let indexes = specs(tables);
    let backend = connection.get_database_backend();
    let catalog = match sql_dialect {
        SqlDialect::Postgres => {
            "information_schema.columns WHERE table_schema = current_schema() AND table_name = lower(?) AND column_name = 'scope'"
        }
        SqlDialect::Sqlite => "pragma_table_info(?, 'main') WHERE name = 'scope' COLLATE NOCASE",
        _ => {
            "information_schema.columns WHERE table_schema = DATABASE() AND table_name = ? AND column_name = 'scope'"
        }
    };
    let probe = crate::seaorm::sql::statement(
        backend,
        &format!("SELECT 1 FROM {catalog}"),
        vec![table.as_str().into()],
    );
    if connection.query_one_raw(probe).await?.is_none() {
        let qualified_table = if sql_dialect == SqlDialect::Sqlite {
            format!("main.{table}")
        } else {
            table.to_owned()
        };
        connection
            .execute_unprepared(&format!(
            "ALTER TABLE {qualified_table} ADD COLUMN scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL DEFAULT ''"
        ))
            .await?;
    }
    for (index, state) in indexes.iter().zip(scope_indexes(connection, tables).await?) {
        if state == ScopeIndex::Legacy {
            let name = &index.name;
            let drop = if sql_dialect.is_mysql_family() {
                format!("ALTER TABLE {table} DROP INDEX {name}")
            } else {
                let schema = crate::seaorm::sql::schema_name(connection).await?;
                format!("DROP INDEX IF EXISTS {schema}.{name}")
            };
            connection.execute_unprepared(&drop).await?;
        }
    }
    if sql_dialect == SqlDialect::Sqlite {
        for index in &indexes {
            let unique = if index.unique { "UNIQUE " } else { "" };
            connection
                .execute_unprepared(&format!(
                    "CREATE {unique}INDEX IF NOT EXISTS main.{} ON {} ({})",
                    index.name, index.table, index.columns
                ))
                .await?;
        }
    } else {
        indexes::ensure(connection, &indexes).await?;
    }
    if scope_indexes(connection, tables).await? != [ScopeIndex::Current; 2] {
        return Err(DbErr::Custom("missing OAuth scope indexes".into()));
    }
    Ok(())
}

fn probe(tables: &OAuthTables, dialect: SqlDialect) -> String {
    let prefix = if dialect == SqlDialect::Sqlite {
        "main."
    } else {
        ""
    };
    format!(
        "SELECT id, scope, provider, external_sub, subject, email, email_verified, profile, linked_at \
         FROM {prefix}{} WHERE 1 = 0",
        tables.identities
    )
}

/// 返回 `kxed_oauth_identities` 的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()` 与业务表在同一迁移锁下执行。
#[cfg(feature = "seaorm-migration")]
pub fn oauth_migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    oauth_migrations_with_tables(OAuthTables::default())
}

/// 返回自定义表名 [`OAuthTables`] 的 SeaORM 迁移条目（含存量表升级 `scope` 列的幂等迁移）。
#[cfg(feature = "seaorm-migration")]
pub fn oauth_migrations_with_tables(
    tables: OAuthTables,
) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
    let create_name = format!("m20261130_000001_{}", tables.identities);
    let scope_name = format!("m20261216_000002_{}_scope", tables.identities);
    let comments_name = format!("m20261220_000001_{}_comments", tables.identities);
    vec![
        Box::new(OAuthIdentitiesTable {
            tables: tables.clone(),
            migration_name: create_name,
        }),
        Box::new(OAuthIdentitiesScopeColumn {
            tables: tables.clone(),
            migration_name: scope_name,
        }),
        Box::new(OAuthIdentitiesComments {
            tables,
            migration_name: comments_name,
        }),
    ]
}

#[cfg(feature = "seaorm-migration")]
struct OAuthIdentitiesTable {
    tables: OAuthTables,
    migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for OAuthIdentitiesTable {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for OAuthIdentitiesTable {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        if sql_dialect == SqlDialect::Sqlite {
            let tx = db.begin().await?;
            ensure_schema(&tx, sql_dialect, &self.tables).await?;
            tx.commit().await
        } else {
            ensure_schema(db, sql_dialect, &self.tables).await
        }
    }

    async fn down(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let prefix = if manager.get_database_backend() == sea_orm::DbBackend::Sqlite {
            "main."
        } else {
            ""
        };
        manager
            .get_connection()
            .execute_unprepared(&format!(
                "DROP TABLE IF EXISTS {prefix}{}",
                self.tables.identities
            ))
            .await?;
        Ok(())
    }
}

#[cfg(feature = "seaorm-migration")]
struct OAuthIdentitiesScopeColumn {
    tables: OAuthTables,
    migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for OAuthIdentitiesScopeColumn {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for OAuthIdentitiesScopeColumn {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        if sql_dialect == SqlDialect::Sqlite {
            let tx = db.begin().await?;
            ensure_scope_column_and_indexes(&tx, sql_dialect, &self.tables).await?;
            tx.commit().await
        } else {
            ensure_scope_column_and_indexes(db, sql_dialect, &self.tables).await
        }
    }

    async fn down(&self, _manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
