use super::entity::{user_recovery_codes, users};
use super::{unavailable, SeaOrmAccounts};
use crate::stateful::store::begin_detached;
use crate::AuthError;
use kxed_plugin_seaorm::{lock_for_ddl, schema_current};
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

/// 逐表的全列探测语句与 entity 声明的全部索引名，供启动时只读目录判断结构是否完整。
fn expected<E: EntityTrait>(
    backend: DbBackend,
    entity: E,
    probes: &mut Vec<String>,
    indexes: &mut Vec<String>,
) {
    let columns: Vec<&str> = <E::Column as sea_orm::Iterable>::iter()
        .map(|column| sea_orm::IdenStatic::as_str(&column))
        .collect();
    probes.push(format!(
        "SELECT {} FROM {} WHERE 1 = 0",
        columns.join(", "),
        sea_orm::EntityName::table_name(&entity)
    ));
    for index in Schema::new(backend).create_index_from_entity(entity) {
        indexes.extend(index.get_index_spec().get_name().map(str::to_owned));
    }
}

async fn current(database: &DatabaseConnection) -> Result<bool, DbErr> {
    let backend = database.get_database_backend();
    let (mut probes, mut indexes) = (Vec::new(), Vec::new());
    expected(backend, users::Entity, &mut probes, &mut indexes);
    expected(
        backend,
        user_recovery_codes::Entity,
        &mut probes,
        &mut indexes,
    );
    schema_current(database, &probes, &indexes).await
}

impl SeaOrmAccounts {
    /// 建 `kxed_users` 与 `kxed_user_recovery_codes`，可在每次启动时执行：结构完整时只读目录，不执行 DDL。
    /// PostgreSQL 上缺结构时在带 `lock_timeout` 的事务里建，用事务级 advisory lock 串行同时启动的进程。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), AuthError> {
        if current(database).await.map_err(unavailable)? {
            return Ok(());
        }
        if database.get_database_backend() != DbBackend::Postgres {
            return create_all(database).await.map_err(unavailable);
        }
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        lock_for_ddl(&transaction, (1803052388, 1970496882))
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
