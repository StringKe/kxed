use super::entity::{user_recovery_codes, users};
use super::{unavailable, SeaOrmAccounts};
use crate::stateful::store::begin_detached;
use crate::AuthError;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, EntityTrait, Schema, TransactionOptions,
};

/// MySQL 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联；其他后端单独建索引。
async fn create<E: EntityTrait, C: ConnectionTrait>(db: &C, entity: E) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let schema = Schema::new(backend);
    let mut table = schema.create_table_from_entity(entity);
    table.if_not_exists();
    let mut indexes = schema.create_index_from_entity(entity);
    if backend == DbBackend::MySql {
        for index in &mut indexes {
            table.index(index);
        }
        indexes.clear();
    }
    db.execute(&table).await?;
    for mut index in indexes {
        db.execute(index.if_not_exists()).await?;
    }
    Ok(())
}

async fn create_all<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    create(db, users::Entity).await?;
    create(db, user_recovery_codes::Entity).await
}

impl SeaOrmAccounts {
    /// 建 `kxed_users` 与 `kxed_user_recovery_codes`，已存在的表与索引保持不动，可在每次启动时执行。
    /// PostgreSQL 上并发 `CREATE TABLE IF NOT EXISTS` 会撞系统目录的唯一约束，多个进程同时启动时用事务级 advisory lock 串行。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), AuthError> {
        if database.get_database_backend() != DbBackend::Postgres {
            return create_all(database).await.map_err(unavailable);
        }
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        transaction
            .execute_unprepared("SELECT pg_advisory_xact_lock(1803052388, 1970496882)")
            .await
            .map_err(unavailable)?;
        create_all(&transaction).await.map_err(unavailable)?;
        transaction.commit().await.map_err(unavailable)
    }
}

/// 只给测试清理共享测试库：按建表的逆序删除。
#[cfg(test)]
pub(crate) async fn drop_tables(database: &DatabaseConnection) -> Result<(), DbErr> {
    use sea_orm::sea_query::Table;
    for table in [
        Table::drop()
            .table(user_recovery_codes::Entity)
            .if_exists()
            .to_owned(),
        Table::drop().table(users::Entity).if_exists().to_owned(),
    ] {
        database.execute(&table).await?;
    }
    Ok(())
}
