//! 迁移锁的持有者是另一个进程：本测试二进制以 `--exact tests::backend::migration_process::holder_entry` 重新执行自己，子进程取得锁、写下标记文件后等父进程放行再迁移。
//! 持有者被 SIGKILL 时连接随进程关闭，锁交给下一个进程；被 SIGSTOP 时连接还在，等锁的进程到期报错，SIGCONT 后持有者照常迁移。轮次用 `--skip` 排除这个入口，单独运行时缺变量即失败。

use super::{scalar, server, unique_table};
use crate::seaorm::{migrate_serialized, MigrationLock, SerializedMigration};
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::{Alias, DynIden, IntoIden};
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::OnceLock;
use std::time::Duration;

const URL: &str = "KXED_TEST_SEAORM_DATABASE_URL";
const CHILD_PREFIX: &str = "KXED_TEST_SEAORM_CHILD_PREFIX";
const CHILD_DIR: &str = "KXED_TEST_SEAORM_CHILD_DIR";
/// 下一个进程等锁的上限：远长于持有者被杀后服务端发现连接关闭的时间。
const LOCK_WAIT: Duration = Duration::from_secs(20);
const SHORT_WAIT: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(50);

/// 迁移记录表与业务表的前缀，也是锁名：两个场景在同一测试进程里并发，各用一个；子进程取父进程交来的那个。
trait Prefix: Send + Sync + 'static {
    fn get() -> &'static str;
}

macro_rules! prefix {
    ($marker:ident, $value:expr) => {
        struct $marker;

        impl Prefix for $marker {
            fn get() -> &'static str {
                static VALUE: OnceLock<String> = OnceLock::new();
                VALUE.get_or_init(|| $value)
            }
        }
    };
}

prefix!(Killed, unique_table("kxed_proc_kill"));
prefix!(Stopped, unique_table("kxed_proc_stop"));
prefix!(
    Inherited,
    std::env::var(CHILD_PREFIX).expect("set by the migration_process parent")
);

struct Migrator<P>(PhantomData<P>);

#[async_trait]
impl<P: Prefix> MigratorTrait for Migrator<P> {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes::<P>(PhantomData))]
    }

    fn migration_table_name() -> DynIden {
        Alias::new(format!("{}_seaql", P::get())).into_iden()
    }
}

/// 不带 `IF NOT EXISTS`：同一个迁移执行第二次时建表失败。
struct CreateNotes<P>(PhantomData<P>);

impl<P: Prefix> MigrationName for CreateNotes<P> {
    fn name(&self) -> &str {
        "m20261023_000001_create_notes"
    }
}

#[async_trait]
impl<P: Prefix> MigrationTrait for CreateNotes<P> {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let create = format!("CREATE TABLE {}_notes (id INTEGER NOT NULL)", P::get());
        manager
            .get_connection()
            .execute_unprepared(&create)
            .await
            .map(drop)
    }
}

fn lock<P: Prefix>(wait: Duration) -> MigrationLock {
    MigrationLock::new(P::get().to_owned()).with_wait(wait)
}

async fn wait_for(path: &Path, what: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !path.exists() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} within EVENT_LIMIT"));
}

#[tokio::test]
#[ignore = "child process entry of the migration_process scenarios"]
async fn holder_entry() {
    let child = |name: &str| std::env::var(name).expect("set by the migration_process parent");
    let dir = PathBuf::from(child(CHILD_DIR));
    let db = Database::connect(child(URL)).await.unwrap();
    let migration = SerializedMigration::begin(&db, lock::<Inherited>(LOCK_WAIT))
        .await
        .unwrap();
    std::fs::write(dir.join("locked"), b"").unwrap();
    wait_for(&dir.join("release"), "the parent released the holder").await;
    migration.up::<Migrator<Inherited>>().await.unwrap();
}

struct Holder {
    child: Child,
    dir: tempfile::TempDir,
}

impl Holder {
    async fn spawn(prefix: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "seaorm::tests::backend::migration_process::holder_entry",
                "--ignored",
                "--nocapture",
            ])
            .env(URL, server())
            .env(CHILD_PREFIX, prefix)
            .env(CHILD_DIR, dir.path())
            .spawn()
            .unwrap();
        let holder = Self { child, dir };
        wait_for(
            &holder.dir.path().join("locked"),
            "the child took the migration lock",
        )
        .await;
        holder
    }

    fn signal(&self, name: &str) {
        let pid = self.child.id().to_string();
        let status = Command::new("kill").args([name, &pid]).status().unwrap();
        assert!(status.success(), "kill {name}");
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn applied<P: Prefix>(db: &DatabaseConnection) -> i64 {
    scalar(db, format!("SELECT COUNT(*) FROM {}_seaql", P::get())).await
}

async fn drop_tables<P: Prefix>(db: &DatabaseConnection) {
    for table in ["notes", "seaql"] {
        let drop = format!("DROP TABLE IF EXISTS {}_{table}", P::get());
        db.execute_unprepared(&drop).await.unwrap();
    }
}

/// 持锁进程被杀：服务端在连接关闭时释放锁，下一个进程在 `lock.wait` 内取得锁，迁移只执行一次。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_killed_holder_releases_the_lock_to_the_next_process() {
    let db = Database::connect(server()).await.unwrap();
    let mut holder = Holder::spawn(Killed::get()).await;
    holder.signal("-KILL");
    holder.child.wait().unwrap();
    migrate_serialized::<Migrator<Killed>>(&db, lock::<Killed>(LOCK_WAIT))
        .await
        .expect("the killed holder's lock is released before lock.wait runs out");
    migrate_serialized::<Migrator<Killed>>(&db, lock::<Killed>(LOCK_WAIT))
        .await
        .unwrap();
    assert_eq!(applied::<Killed>(&db).await, 1);
    drop_tables::<Killed>(&db).await;
}

/// 持锁进程被冻结：锁一直被占，等锁的进程到期报错、什么都不执行；恢复并放行后持有者完成迁移，只执行一次。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_stopped_holder_keeps_the_lock_until_it_resumes() {
    let db = Database::connect(server()).await.unwrap();
    let mut holder = Holder::spawn(Stopped::get()).await;
    holder.signal("-STOP");
    let error = migrate_serialized::<Migrator<Stopped>>(&db, lock::<Stopped>(SHORT_WAIT))
        .await
        .expect_err("a frozen holder still holds the lock");
    if db.get_database_backend() == DbBackend::MySql {
        assert!(
            error.to_string().contains("was not acquired within 1s"),
            "{error}"
        );
    }
    holder.signal("-CONT");
    std::fs::write(holder.dir.path().join("release"), b"").unwrap();
    let status = holder.child.wait().unwrap();
    assert!(
        status.success(),
        "the resumed holder finishes its migration: {status}"
    );
    assert_eq!(applied::<Stopped>(&db).await, 1);
    migrate_serialized::<Migrator<Stopped>>(&db, lock::<Stopped>(SHORT_WAIT))
        .await
        .unwrap();
    assert_eq!(applied::<Stopped>(&db).await, 1);
    drop_tables::<Stopped>(&db).await;
}
