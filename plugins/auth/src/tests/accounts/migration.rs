//! 账户表的启动迁移：结构完整时只读目录，缺结构或排序规则不对时在等锁上限内执行 DDL，被业务事务或另一个进程挡住时失败而不是排队。

use crate::SeaOrmAccounts;
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait};

/// MySQL 上排序规则不对的旧账户表由 migrate 就地转成 `utf8mb4_bin`，随后 contract 里只差重音的两个用户名各自注册成功；
/// 写事务持表时转换在 `lock_wait_timeout` 后失败而不是排队。PostgreSQL 与 SQLite 没有可选的排序规则；
/// TiDB 的非二进制排序规则依赖集群开关，这一步只在 MySQL 上做。
pub(super) async fn migrate_converts_a_non_binary_username_column(url: &str) {
    let database = sea_orm::Database::connect(url).await.unwrap();
    let backend = database.get_database_backend();
    let version = Statement::from_string(backend, "SELECT VERSION()");
    let mysql = backend == DbBackend::MySql
        && !database
            .query_one_raw(version)
            .await
            .unwrap()
            .unwrap()
            .try_get_by_index::<String>(0)
            .unwrap()
            .contains("TiDB");
    if mysql {
        SeaOrmAccounts::migrate(&database).await.unwrap();
        database
            .execute_unprepared(
                "ALTER TABLE kxed_users CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci",
            )
            .await
            .unwrap();
        let writer = database.begin().await.unwrap();
        writer
            .execute_unprepared("UPDATE kxed_users SET username = username WHERE 1 = 0")
            .await
            .unwrap();
        let blocked = tokio::time::timeout(EVENT_LIMIT, SeaOrmAccounts::migrate(&database))
            .await
            .expect("the conversion must not wait for writers indefinitely");
        assert!(blocked.is_err(), "{blocked:?}");
        writer.rollback().await.unwrap();
        SeaOrmAccounts::migrate(&database).await.unwrap();
    }
    if backend == DbBackend::MySql {
        held_ddl_lock_fails_the_migration(&database).await;
        // 建表后锁要立刻空出：留在池里某条连接上时，下一个用到别的连接的进程会等满 5 秒后失败。
        SeaOrmAccounts::migrate(&database).await.unwrap();
        let free = "SELECT CAST(IS_FREE_LOCK('kxed_accounts_ddl') AS SIGNED)";
        let row = database
            .query_one_raw(Statement::from_string(backend, free))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get_by_index::<i64>(0).unwrap(), 1);
    }
    database.close().await.unwrap();
}

/// 另一个进程持有 `kxed_accounts_ddl` 时，缺表的 migrate 等满 5 秒后失败而不是重复建表；锁释放后迁移补齐。
/// 持锁方在事务里拿锁，保证与 migrate 不是池里的同一条连接。
async fn held_ddl_lock_fails_the_migration(database: &DatabaseConnection) {
    let backend = DbBackend::MySql;
    crate::accounts::drop_tables(database).await.unwrap();
    let holder = database.begin().await.unwrap();
    let acquire = "SELECT CAST(GET_LOCK('kxed_accounts_ddl', 0) AS SIGNED)";
    let row = holder
        .query_one_raw(Statement::from_string(backend, acquire))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get_by_index::<i64>(0).unwrap(), 1);
    let blocked = tokio::time::timeout(EVENT_LIMIT, SeaOrmAccounts::migrate(database))
        .await
        .expect("the migration must give up on a held DDL lock");
    assert!(blocked.is_err(), "{blocked:?}");
    let release = "SELECT RELEASE_LOCK('kxed_accounts_ddl')";
    holder
        .query_one_raw(Statement::from_string(backend, release))
        .await
        .unwrap();
    holder.rollback().await.unwrap();
}

/// 结构完整时 migrate 只读目录，写事务持锁期间启动不排队；与 `contract` 串行，避免它收尾删表时并发。
pub(super) async fn migrate_skips_ddl_while_a_writer_holds_the_table(url: &str) {
    let database = sea_orm::Database::connect(url).await.unwrap();
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_user_recovery_codes SET code_hash = code_hash WHERE 1 = 0")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(EVENT_LIMIT, SeaOrmAccounts::migrate(&database)).await;
    assert!(matches!(migrated, Ok(Ok(()))), "{migrated:?}");
    writer.rollback().await.unwrap();
    database.close().await.unwrap();
}

/// PostgreSQL 上缺索引时 migrate 要执行 DDL：写事务持锁时它在 `lock_timeout` 后失败而不是排队，锁释放后再次迁移补齐。
pub(super) async fn blocked_migration_fails_closed(url: &str) {
    let database = sea_orm::Database::connect(url).await.unwrap();
    if database.get_database_backend() != DbBackend::Postgres {
        return database.close().await.unwrap();
    }
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let index = |sql: &str| Statement::from_string(DbBackend::Postgres, sql);
    let found = "SELECT indexname FROM pg_indexes WHERE schemaname = current_schema() \
                 AND tablename = 'kxed_user_recovery_codes' AND indexname <> 'kxed_user_recovery_codes_pkey'";
    let name: String = database
        .query_one_raw(index(found))
        .await
        .unwrap()
        .expect("the recovery code table has a secondary index")
        .try_get_by_index(0)
        .unwrap();
    database
        .execute_unprepared(&format!("DROP INDEX \"{name}\""))
        .await
        .unwrap();
    let writer = database.begin().await.unwrap();
    writer
        .execute_unprepared("UPDATE kxed_user_recovery_codes SET code_hash = code_hash WHERE 1 = 0")
        .await
        .unwrap();
    let migrated = tokio::time::timeout(EVENT_LIMIT, SeaOrmAccounts::migrate(&database))
        .await
        .expect("the migration must not wait for writers indefinitely");
    assert!(migrated.is_err(), "{migrated:?}");
    writer.rollback().await.unwrap();
    SeaOrmAccounts::migrate(&database).await.unwrap();
    let restored = format!("SELECT to_regclass('\"{name}\"') IS NOT NULL");
    let row = database.query_one_raw(index(&restored)).await.unwrap();
    assert!(row.unwrap().try_get_by_index::<bool>(0).unwrap());
    database.close().await.unwrap();
}
