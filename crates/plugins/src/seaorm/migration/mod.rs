//! 多进程同时启动时串行执行业务表迁移，各后端的取锁方式与边界见 `README.md` 的「业务表迁移」。

mod fresh;
mod lock;
mod ops;
mod plan;
mod registry;
#[cfg(test)]
mod registry_tests;
mod rollback;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;
mod tidb_lock;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tidb_lock_tests;
mod traced;

pub(crate) use lock::{up_combined, up_static};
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
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use sea_orm_migration::{MigrationStatus, MigratorTrait, MigratorTraitSelf};
use std::borrow::Cow;
use std::time::Duration;

/// MySQL 与 TiDB 的 `GET_LOCK` 只接受不超过 64 个字符的锁名。
pub(super) const MAX_LOCK_NAME: usize = 64;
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

enum HeldLock {
    None,
    Mysql(Cow<'static, str>),
    TiDb(tidb_lock::TableLease),
}

/// 持有迁移锁的事务。用 [`Self::transaction`] 在迁移前执行同一事务里的前置步骤，再以 [`Self::up`]、[`Self::up_steps`] 或 [`Self::down`] 结束；中途放弃时调用 [`Self::abort`]，否则 MySQL 的锁留在归还连接池的连接上。
pub struct SerializedMigration {
    transaction: DatabaseTransaction,
    held: HeldLock,
}

/// 按 `lock` 串行执行 `M` 的全部待执行迁移，TiDB 无 pending 迁移时走只读快速路径零写入返回。
/// # Errors
/// 锁名非法、取锁超时、迁移失败、提交失败或后端不是 PostgreSQL、MySQL、TiDB、SQLite 时返回错误。
pub async fn migrate_serialized<M: MigratorTrait>(
    db: &DatabaseConnection,
    lock: MigrationLock,
) -> Result<(), DbErr> {
    lock::up_static::<M>(db, lock, None).await.map(drop)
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
        lock::validate_lock_name(&lock.name)?;
        let kind = lock::resolve_lock_kind(db).await?;
        let tidb_lease = if kind == lock::MigrationLockKind::TiDbTableLease {
            Some(tidb_lock::acquire_table_lease(db, &lock.name, lock.wait).await?)
        } else {
            None
        };
        let options = TransactionOptions {
            sqlite_transaction_mode: (kind == lock::MigrationLockKind::SqliteImmediate)
                .then_some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        };
        let transaction = match db.begin_with_options(options).await {
            Ok(transaction) => transaction,
            Err(error) => {
                if let Some(lease) = tidb_lease {
                    if let Err(release_err) = lease.release().await {
                        crate::seaorm::connection::cause::warn(
                            "migration table lease release failed after begin error",
                            &release_err,
                        );
                    }
                }
                return Err(error);
            }
        };
        let held = match kind {
            lock::MigrationLockKind::PostgresAdvisory => {
                lock::postgres_lock(&transaction, &lock).await?;
                HeldLock::None
            }
            lock::MigrationLockKind::MysqlGetLock => {
                lock::mysql_lock(&transaction, &lock).await?;
                HeldLock::Mysql(lock.name)
            }
            lock::MigrationLockKind::TiDbTableLease => {
                HeldLock::TiDb(tidb_lease.expect("TiDB lease acquired before begin"))
            }
            lock::MigrationLockKind::SqliteImmediate => HeldLock::None,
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
        match held {
            HeldLock::None => transaction.rollback().await,
            HeldLock::Mysql(name) => {
                transaction.execute_unprepared("ROLLBACK").await?;
                let released = lock::mysql_release(&transaction, &name).await;
                transaction.rollback().await?;
                released
            }
            HeldLock::TiDb(lease) => {
                let rolled = transaction.rollback().await;
                let released = lease.release().await;
                rolled.and(released)
            }
        }
    }

    async fn finish(self, migrated: Result<(), DbErr>) -> Result<(), DbErr> {
        let Self { transaction, held } = self;
        match held {
            HeldLock::None => match migrated {
                Ok(()) => transaction.commit().await,
                Err(error) => {
                    hand_back(transaction).await;
                    Err(error)
                }
            },
            HeldLock::Mysql(name) => {
                // `GET_LOCK` 属于连接：先在同一连接上结束事务再释放锁，否则下一个进程会在提交前看到未完成的迁移。
                let end = if migrated.is_ok() {
                    "COMMIT"
                } else {
                    "ROLLBACK"
                };
                let ended = transaction.execute_unprepared(end).await.map(drop);
                let released = lock::mysql_release(&transaction, &name).await;
                hand_back(transaction).await;
                migrated.and(ended).and(released)
            }
            HeldLock::TiDb(lease) => {
                let ended = match &migrated {
                    Ok(()) => transaction.commit().await,
                    Err(_) => {
                        hand_back(transaction).await;
                        Ok(())
                    }
                };
                let released = lease.release().await;
                migrated.and(ended).and(released)
            }
        }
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
