//! 迁移失败、取锁超时与 abort 之后锁都被释放：下一个进程不必等到连接关闭或 `lock.wait` 到期才能迁移。

use super::{scalar, server, unique_table};
use crate::seaorm::{MigrationLock, SerializedMigration, migrate_serialized};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::{Alias, DynIden, IntoIden};
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static FAIL: AtomicBool = AtomicBool::new(true);
static PREFIX: OnceLock<String> = OnceLock::new();

fn prefix() -> &'static str {
    PREFIX.get_or_init(|| unique_table("kxed_release"))
}

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(Flaky)]
    }

    fn migration_table_name() -> DynIden {
        Alias::new(format!("{}_seaql", prefix())).into_iden()
    }
}

/// 建表后按开关失败；`IF NOT EXISTS` 让它在 MySQL 系 DDL 已隐式提交后仍可重跑。
struct Flaky;

impl MigrationName for Flaky {
    fn name(&self) -> &str {
        "m20261009_000002_flaky"
    }
}

#[async_trait]
impl MigrationTrait for Flaky {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let create = format!(
            "CREATE TABLE IF NOT EXISTS {}_flaky (id INTEGER NOT NULL)",
            prefix()
        );
        manager.get_connection().execute_unprepared(&create).await?;
        if FAIL.load(Ordering::SeqCst) {
            return Err(DbErr::Custom("injected migration failure".into()));
        }
        Ok(())
    }
}

async fn lock_is_free(db: &DatabaseConnection, name: &str) -> bool {
    let free = Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT CAST(IS_FREE_LOCK(?) AS SIGNED)",
        [name.to_owned().into()],
    );
    let row = db.query_one_raw(free).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap() == 1
}

async fn table_exists(db: &DatabaseConnection, table: &str) -> bool {
    let sql = match db.get_database_backend() {
        DbBackend::Postgres => {
            format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_name = '{table}'")
        }
        _ => format!(
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = '{table}'"
        ),
    };
    scalar(db, sql).await == 1
}

fn short_wait(name: &str) -> MigrationLock {
    MigrationLock::new(name.to_owned()).with_wait(Duration::from_secs(1))
}

/// PostgreSQL 回滚前置 DDL，MySQL 与 TiDB 的 DDL 已隐式提交；两者的锁都在返回前释放，重跑立即成功。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_failed_migration_releases_the_lock_and_can_be_rerun() {
    let db = Database::connect(server()).await.unwrap();
    let flaky = format!("{}_flaky", prefix());
    let error = migrate_serialized::<Migrator>(&db, short_wait(prefix()))
        .await
        .expect_err("the injected failure must surface");
    assert!(
        error.to_string().contains("injected migration failure"),
        "{error}"
    );
    match db.get_database_backend() {
        DbBackend::MySql => {
            assert!(
                lock_is_free(&db, prefix()).await,
                "the lock outlived the failure"
            );
            assert!(
                table_exists(&db, &flaky).await,
                "MySQL DDL commits implicitly"
            );
        }
        _ => assert!(
            !table_exists(&db, &flaky).await,
            "the transaction rolled back"
        ),
    }

    FAIL.store(false, Ordering::SeqCst);
    let other = Database::connect(server()).await.unwrap();
    migrate_serialized::<Migrator>(&other, short_wait(prefix()))
        .await
        .unwrap();
    let recorded = format!("SELECT COUNT(*) FROM {}_seaql", prefix());
    assert_eq!(scalar(&db, recorded).await, 1);
    for table in ["flaky", "seaql"] {
        let drop = format!("DROP TABLE {}_{table}", prefix());
        db.execute_unprepared(&drop).await.unwrap();
    }
}

/// 另一个连接池持锁时，`lock.wait` 到期返回错误而不是一直等；持有方 abort 后锁立即可取。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_held_lock_times_out_and_abort_releases_it() {
    let name = unique_table("kxed_held");
    let holder_db = Database::connect(server()).await.unwrap();
    let waiter_db = Database::connect(server()).await.unwrap();
    let holder = SerializedMigration::begin(&holder_db, short_wait(&name))
        .await
        .unwrap();
    let timed_out = SerializedMigration::begin(&waiter_db, short_wait(&name)).await;
    let error = timed_out.err().expect("a held lock must not be acquired");
    if waiter_db.get_database_backend() == DbBackend::MySql {
        assert!(
            error.to_string().contains("was not acquired within 1s"),
            "{error}"
        );
    }

    holder.abort().await.unwrap();
    if holder_db.get_database_backend() == DbBackend::MySql {
        assert!(
            lock_is_free(&holder_db, &name).await,
            "abort left the lock held"
        );
    }
    SerializedMigration::begin(&waiter_db, short_wait(&name))
        .await
        .expect("the aborted holder released the lock")
        .abort()
        .await
        .unwrap();
}
