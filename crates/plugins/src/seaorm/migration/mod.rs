//! 多进程同时启动时串行执行业务表迁移，各后端的取锁方式与边界见 `README.md` 的「业务表迁移」。

mod fresh;
mod ops;
mod plan;
mod registry;
#[cfg(test)]
mod registry_tests;
mod rollback;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;
mod traced;

pub(crate) use ops::MigrationOps;
pub use ops::{MigrationState, SeaOrmMigrations};
pub(crate) use plan::{AppMigrationsFn, CombinedMigrator};
pub use plan::{PluginMigrations, PRIORITY_ACCOUNTS, PRIORITY_AUDIT, PRIORITY_PLUGIN};
pub use registry::{
    app_pending_migrations, is_registered_plugin_migration, load_app_migration_models,
    registered_plugin_migrations,
};
pub use rollback::RollbackError;

use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, DbErr,
    SqliteTransactionMode, Statement, TransactionOptions, TransactionTrait,
};
use sea_orm_migration::{MigrationStatus, MigratorTrait, MigratorTraitSelf};
use std::borrow::Cow;
use std::time::Duration;

/// MySQL 与 TiDB 的 `GET_LOCK` 只接受不超过 64 个字符的锁名。
const MAX_LOCK_NAME: usize = 64;
const DEFAULT_WAIT: Duration = Duration::from_secs(60);

/// 全集群一致的迁移锁：名字同时是 MySQL/TiDB 的 `GET_LOCK` 锁名与 PostgreSQL advisory lock 键的来源。
#[derive(Clone, Debug)]
pub struct MigrationLock {
    name: Cow<'static, str>,
    wait: Duration,
}

impl MigrationLock {
    /// 等待上限默认 60s。名字为空或超过 64 个字符时 [`SerializedMigration::begin`] 返回错误。
    pub fn new(name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            name: name.into(),
            wait: DEFAULT_WAIT,
        }
    }

    /// 取锁的等待上限。SQLite 排队写锁的上限来自连接的 `busy_timeout`，不受这个值约束。
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// 持有迁移锁的事务。用 [`Self::transaction`] 在迁移前执行同一事务里的前置步骤，再以 [`Self::up`]、[`Self::up_steps`] 或 [`Self::down`] 结束；中途放弃时调用 [`Self::abort`]，否则 MySQL 的锁留在归还连接池的连接上。
pub struct SerializedMigration {
    transaction: DatabaseTransaction,
    held: Option<Cow<'static, str>>,
}

/// 按 `lock` 串行执行 `M` 的全部待执行迁移，等价于 `SerializedMigration::begin` 后直接 `up::<M>()`。
/// # Errors
/// 锁名非法、取锁超时、迁移失败、提交失败或后端不是 PostgreSQL、MySQL、TiDB、SQLite 时返回错误。
pub async fn migrate_serialized<M: MigratorTrait>(
    db: &DatabaseConnection,
    lock: MigrationLock,
) -> Result<(), DbErr> {
    SerializedMigration::begin(db, lock).await?.up::<M>().await
}

/// 按 `lock` 串行回滚 `M` 最近执行的 `steps` 个迁移，与 [`migrate_serialized`] 用同一把锁。
/// # Errors
/// 与 [`migrate_serialized`] 相同；迁移的 `down` 失败时整体回滚（MySQL 与 TiDB 上已执行的 DDL 除外）。
pub async fn down_serialized<M: MigratorTrait>(
    db: &DatabaseConnection,
    lock: MigrationLock,
    steps: u32,
) -> Result<(), DbErr> {
    SerializedMigration::begin(db, lock)
        .await?
        .down::<M>(steps)
        .await
}

impl SerializedMigration {
    /// 开启迁移事务并取得锁；返回时其他进程的同名迁移在锁外等待。
    /// # Errors
    /// 锁名非法、`lock.wait` 内没有取得锁或后端不受支持时返回错误，事务随之回滚。
    pub async fn begin(db: &DatabaseConnection, lock: MigrationLock) -> Result<Self, DbErr> {
        if lock.name.is_empty() || lock.name.chars().count() > MAX_LOCK_NAME {
            return Err(DbErr::Custom(format!(
                "migration lock name must be 1..={MAX_LOCK_NAME} characters"
            )));
        }
        let backend = db.get_database_backend();
        let options = TransactionOptions {
            sqlite_transaction_mode: (backend == DbBackend::Sqlite)
                .then_some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        };
        let transaction = db.begin_with_options(options).await?;
        let held = match backend {
            DbBackend::Postgres => {
                postgres_lock(&transaction, &lock).await?;
                None
            }
            DbBackend::MySql => {
                mysql_lock(&transaction, &lock).await?;
                Some(lock.name)
            }
            DbBackend::Sqlite => None,
            other => {
                return Err(DbErr::BackendNotSupported {
                    db: other.as_str(),
                    ctx: "kxed serialized migration",
                })
            }
        };
        Ok(Self { transaction, held })
    }

    /// 迁移事务本身：在 `up` 之前执行的步骤（例如账户表迁移）与迁移一起提交或回滚。
    pub fn transaction(&self) -> &DatabaseTransaction {
        &self.transaction
    }

    /// 执行 `M` 的全部待执行迁移，成功后提交并释放锁；失败时回滚并释放锁。
    /// # Errors
    /// 迁移、提交或释放锁失败时返回错误；迁移失败优先返回迁移的错误。
    pub async fn up<M: MigratorTrait>(self) -> Result<(), DbErr> {
        self.apply::<M>(None).await.map(drop)
    }

    /// 只执行 `M` 最早的 `steps` 个待执行迁移，其余与 [`Self::up`] 相同。
    /// # Errors
    /// 与 [`Self::up`] 相同。
    pub async fn up_steps<M: MigratorTrait>(self, steps: u32) -> Result<(), DbErr> {
        self.apply::<M>(Some(steps)).await.map(drop)
    }

    /// 从最近执行的迁移开始回滚 `steps` 个，成功后提交并释放锁；失败时回滚事务并释放锁。
    /// # Errors
    /// 与 [`Self::up`] 相同。
    pub async fn down<M: MigratorTrait>(self, steps: u32) -> Result<(), DbErr> {
        let rolled = self.roll_back::<M>(steps).await;
        rolled.map(drop).map_err(|interrupted| interrupted.error)
    }

    /// 返回本次执行的迁移名：先在锁内读状态再逐条执行，失败时记录具体迁移名与数据库原始报错。
    pub(crate) async fn apply<M: MigratorTrait>(
        self,
        steps: Option<u32>,
    ) -> Result<Vec<String>, DbErr> {
        let planned = match self.planned::<M>(MigrationStatus::Pending).await {
            Ok(names) => take(names, steps),
            Err(error) => return Err(self.give_up(error).await),
        };
        let mut migrated = Ok(());
        for name in &planned {
            if let Err(error) = M::up(&self.transaction, Some(1)).await {
                crate::seaorm::connection::cause::warn_migration(
                    "database migration step failed",
                    Some(name),
                    Some("up"),
                    &error,
                );
                migrated = Err(error);
                break;
            }
        }
        self.finish(migrated).await?;
        Ok(planned)
    }

    /// 运行期聚合迁移器的串行 `up`，语义与 [`Self::apply`] 一致。
    pub(crate) async fn apply_self<M: MigratorTraitSelf>(
        self,
        migrator: &M,
        steps: Option<u32>,
    ) -> Result<Vec<String>, DbErr> {
        let planned = match self.planned_self(migrator, MigrationStatus::Pending).await {
            Ok(names) => names,
            Err(error) => return Err(self.give_up(error).await),
        };
        let migrated = migrator.up(&self.transaction, steps).await;
        self.finish(migrated).await?;
        Ok(take(planned, steps))
    }

    async fn planned<M: MigratorTrait>(
        &self,
        status: MigrationStatus,
    ) -> Result<Vec<String>, DbErr> {
        Ok(M::get_migration_with_status(&self.transaction)
            .await?
            .into_iter()
            .filter(|migration| migration.status() == status)
            .map(|migration| migration.name().to_owned())
            .collect())
    }

    pub(super) async fn planned_self<M: MigratorTraitSelf>(
        &self,
        migrator: &M,
        status: MigrationStatus,
    ) -> Result<Vec<String>, DbErr> {
        Ok(migrator
            .get_migration_with_status(&self.transaction)
            .await?
            .into_iter()
            .filter(|migration| migration.status() == status)
            .map(|migration| migration.name().to_owned())
            .collect())
    }

    async fn give_up(self, error: DbErr) -> DbErr {
        if let Err(abort) = self.abort().await {
            crate::seaorm::connection::cause::warn("migration lock release failed", &abort);
        }
        error
    }

    /// 回滚迁移事务并释放锁。
    /// # Errors
    /// 回滚或释放锁失败时返回错误。
    pub async fn abort(self) -> Result<(), DbErr> {
        let Self { transaction, held } = self;
        let Some(name) = held else {
            return transaction.rollback().await;
        };
        transaction.execute_unprepared("ROLLBACK").await?;
        let released = mysql_release(&transaction, &name).await;
        transaction.rollback().await?;
        released
    }

    async fn finish(self, migrated: Result<(), DbErr>) -> Result<(), DbErr> {
        let Self { transaction, held } = self;
        let Some(name) = held else {
            return match migrated {
                Ok(()) => transaction.commit().await,
                Err(error) => {
                    hand_back(transaction).await;
                    Err(error)
                }
            };
        };
        // `GET_LOCK` 属于连接：先在同一连接上结束事务再释放锁，否则下一个进程会在提交前看到未完成的迁移。
        let end = if migrated.is_ok() {
            "COMMIT"
        } else {
            "ROLLBACK"
        };
        let ended = transaction.execute_unprepared(end).await.map(drop);
        let released = mysql_release(&transaction, &name).await;
        hand_back(transaction).await;
        migrated.and(ended).and(released)
    }
}

fn take(names: Vec<String>, steps: Option<u32>) -> Vec<String> {
    let limit = steps.map_or(usize::MAX, |steps| {
        usize::try_from(steps).unwrap_or(usize::MAX)
    });
    names.into_iter().take(limit).collect()
}

/// 事务已在服务端结束或迁移已经失败时，回滚只为交还连接，它的失败不覆盖调用方拿到的结果。
async fn hand_back(transaction: DatabaseTransaction) {
    if let Err(error) = transaction.rollback().await {
        crate::seaorm::connection::cause::warn("migration transaction rollback failed", &error);
    }
}

async fn postgres_lock(
    transaction: &DatabaseTransaction,
    lock: &MigrationLock,
) -> Result<(), DbErr> {
    // 0 表示不限时，至少取 1ms；PostgreSQL 的上限是 i32::MAX 毫秒。
    let millis = lock
        .wait
        .as_millis()
        .clamp(1, u128::from(i32::MAX.unsigned_abs()));
    let bounded = format!("SET LOCAL lock_timeout = '{millis}ms'");
    transaction.execute_unprepared(&bounded).await?;
    let acquire = Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        [lock.name.to_string().into()],
    );
    transaction.query_one_raw(acquire).await?;
    transaction
        .execute_unprepared("SET LOCAL lock_timeout = DEFAULT")
        .await
        .map(drop)
}

async fn mysql_lock(transaction: &DatabaseTransaction, lock: &MigrationLock) -> Result<(), DbErr> {
    let seconds = i64::try_from(lock.wait.as_secs().max(1)).unwrap_or(i64::MAX);
    let acquire = Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT CAST(COALESCE(GET_LOCK(?, ?), 0) AS SIGNED) AS locked",
        [lock.name.to_string().into(), seconds.into()],
    );
    let locked = transaction
        .query_one_raw(acquire)
        .await?
        .map(|row| row.try_get::<i64>("", "locked"))
        .transpose()?;
    if locked == Some(1) {
        return Ok(());
    }
    Err(DbErr::Custom(format!(
        "migration lock {} was not acquired within {seconds}s",
        lock.name
    )))
}

async fn mysql_release(transaction: &DatabaseTransaction, name: &str) -> Result<(), DbErr> {
    let release =
        Statement::from_sql_and_values(DbBackend::MySql, "SELECT RELEASE_LOCK(?)", [name.into()]);
    transaction.query_one_raw(release).await.map(drop)
}
