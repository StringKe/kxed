use super::entity::{user_recovery_codes, users};
use super::{unavailable, SeaOrmAccounts};
use crate::auth::stateful::store::begin_detached;
use crate::auth::AuthError;
use crate::seaorm::{lock_for_ddl_named, schema_current};
use kxed_core::database::table_identity;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr, EntityTrait,
    Schema, Statement, TransactionOptions,
};

/// MySQL 不支持 `CREATE INDEX IF NOT EXISTS`，索引随建表语句内联并指定 `utf8mb4_bin` 按规整字节比较用户名；其他后端单独幂等建索引。
async fn create<E: EntityTrait, C: ConnectionTrait>(db: &C, entity: E) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let schema = Schema::new(backend);
    let mut table = schema.create_table_from_entity(entity);
    table.if_not_exists();
    let mut indexes = schema.create_index_from_entity(entity);
    if backend == DbBackend::MySql {
        table
            .engine("InnoDB")
            .character_set("utf8mb4")
            .collate("utf8mb4_bin");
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
    Ok(schema_current(database, &probes, &indexes).await? && binary_usernames(database).await?)
}

/// 只有 MySQL 与 TiDB 的用户名列有排序规则可选，其他后端按字节比较。
async fn binary_usernames(database: &impl ConnectionTrait) -> Result<bool, DbErr> {
    let backend = database.get_database_backend();
    if backend != DbBackend::MySql {
        return Ok(true);
    }
    let sql = "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = DATABASE() \
               AND table_name = 'kxed_users' AND column_name = 'username' AND collation_name = 'utf8mb4_bin'";
    let found = match database
        .query_one_raw(Statement::from_string(backend, sql))
        .await?
    {
        Some(row) => row.try_get_by_index::<i64>(0)?,
        None => 0,
    };
    Ok(found == 1)
}

/// MySQL 与 TiDB 的 DDL 在同一会话内执行：设 5 秒 `lock_wait_timeout` 避免排在业务事务后阻塞，以 `GET_LOCK` 串行并发启动进程，获锁后复核排序规则以保证转换只执行一次。
async fn mysql_ddl(transaction: &DatabaseTransaction) -> Result<(), DbErr> {
    transaction
        .execute_unprepared("SET SESSION lock_wait_timeout = 5")
        .await?;
    let acquire = Statement::from_string(
        DbBackend::MySql,
        "SELECT CAST(COALESCE(GET_LOCK('kxed_accounts_ddl', 5), 0) AS SIGNED)",
    );
    let locked = match transaction.query_one_raw(acquire).await? {
        Some(row) => row.try_get_by_index::<i64>(0)?,
        None => 0,
    };
    if locked != 1 {
        return Err(DbErr::Custom(
            "account table DDL lock kxed_accounts_ddl was not acquired within 5s".to_owned(),
        ));
    }
    let migrated = convert(transaction).await;
    // TiDB 上经 `execute_unprepared` 发出的 `SELECT RELEASE_LOCK` 不释放锁，要按查询取回结果行。
    let release =
        Statement::from_string(DbBackend::MySql, "SELECT RELEASE_LOCK('kxed_accounts_ddl')");
    let released = transaction.query_one_raw(release).await.map(drop);
    migrated.and(released)
}

async fn convert(transaction: &DatabaseTransaction) -> Result<(), DbErr> {
    create_all(transaction).await?;
    if !binary_usernames(transaction).await? {
        transaction
            .execute_unprepared(
                "ALTER TABLE kxed_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_bin",
            )
            .await?;
    }
    Ok(())
}

pub(super) const ACCOUNT_TABLE: &str = "kxed_users";

/// 连接解析到的账户表的身份，与 Task 的 `.within` 同一比法，见 [`table_identity`]；内存 SQLite 返回 `None`，不比对。
pub(super) async fn identity<C: ConnectionTrait>(connection: &C) -> Result<Option<String>, DbErr> {
    table_identity(connection, ACCOUNT_TABLE).await
}

impl SeaOrmAccounts {
    /// 幂等建立 `kxed_users` 与 `kxed_user_recovery_codes`：表与索引结构已完整且排序规则正确时仅只读探测目录，不执行 DDL。
    /// PostgreSQL 在带 `lock_timeout` 的事务中以 advisory lock 串行建表；MySQL 与 TiDB 设 5 秒等锁上限并以 `GET_LOCK` 串行建表，同时将非 `utf8mb4_bin` 的 `kxed_users` 就地转换（不改动已存储用户名）。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), AuthError> {
        if current(database).await.map_err(unavailable)? {
            return Ok(());
        }
        let backend = database.get_database_backend();
        if backend == DbBackend::Sqlite {
            return create_all(database).await.map_err(unavailable);
        }
        let transaction = begin_detached(database, TransactionOptions::default()).await?;
        if backend == DbBackend::MySql {
            // 会话设置与 `GET_LOCK` 都属于连接，交还池之前还原；ALTER 已隐式提交，回滚只为交还连接。
            let migrated = mysql_ddl(&transaction).await;
            let restored = transaction
                .execute_unprepared("SET SESSION lock_wait_timeout = DEFAULT")
                .await
                .map(drop);
            let handed = transaction.rollback().await;
            return migrated.and(restored).and(handed).map_err(unavailable);
        }
        lock_for_ddl_named(&transaction, "auth_accounts")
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
