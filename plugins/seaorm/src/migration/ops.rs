use super::{MigrationLock, RollbackError, SerializedMigration};
use sea_orm::{DatabaseConnection, DbErr};
use sea_orm_migration::{MigrationStatus, MigratorTrait};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type OpFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, DbErr>> + Send + 'a>>;
type DownFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<String>, RollbackError>> + Send + 'a>>;

/// `SeaOrmPlugin::migrate` 登记时把泛型 `M` 固定成函数指针，plugin 与 [`SeaOrmMigrations`] 都不必带类型参数。
#[derive(Clone, Copy)]
pub(crate) struct MigrationOps {
    pub(crate) up:
        for<'a> fn(&'a DatabaseConnection, MigrationLock, Option<u32>) -> OpFuture<'a, Vec<String>>,
    pub(crate) down: for<'a> fn(&'a DatabaseConnection, MigrationLock, u32) -> DownFuture<'a>,
    pub(crate) status: for<'a> fn(&'a DatabaseConnection) -> OpFuture<'a, Vec<MigrationState>>,
}

impl MigrationOps {
    pub(crate) fn of<M: MigratorTrait + 'static>() -> Self {
        Self {
            up: up::<M>,
            down: down::<M>,
            status: status::<M>,
        }
    }
}

fn up<M: MigratorTrait + 'static>(
    db: &DatabaseConnection,
    lock: MigrationLock,
    steps: Option<u32>,
) -> OpFuture<'_, Vec<String>> {
    Box::pin(async move {
        SerializedMigration::begin(db, lock)
            .await?
            .apply::<M>(steps)
            .await
    })
}

fn down<M: MigratorTrait + 'static>(
    db: &DatabaseConnection,
    lock: MigrationLock,
    steps: u32,
) -> DownFuture<'_> {
    Box::pin(async move {
        let migration = SerializedMigration::begin(db, lock)
            .await
            .map_err(RollbackError::before_rollback)?;
        let interrupted = match migration.roll_back::<M>(steps).await {
            Ok(names) => return Ok(names),
            Err(interrupted) => interrupted,
        };
        // 事务已经结束，这时读到的才是留在库里的状态：只有 DDL 隐式提交的后端会留下已回滚的迁移。
        let states = status::<M>(db).await;
        if let Err(error) = &states {
            crate::cause::warn("migration status read failed after a rollback error", error);
        }
        let (rolled_back, state_unknown) = left_rolled_back(interrupted.planned, states.ok());
        Err(RollbackError {
            migration: interrupted.migration,
            rolled_back,
            state_unknown,
            error: interrupted.error,
        })
    })
}

/// 计划回滚的迁移里现在读作待执行的那些留在了库里。状态读不出来时不能当成「没有留下」：
/// 只要计划过回滚就标成未知，由调用方提示先看 `migrate status`。
fn left_rolled_back(
    planned: Vec<String>,
    states: Option<Vec<MigrationState>>,
) -> (Vec<String>, bool) {
    let Some(states) = states else {
        return (Vec::new(), !planned.is_empty());
    };
    let pending = |name: &String| {
        states
            .iter()
            .any(|state| !state.applied && state.name == *name)
    };
    (planned.into_iter().filter(pending).collect(), false)
}

/// 只读查询：`seaql_migrations` 表不存在时全部算待执行，查看状态不建表。
fn status<M: MigratorTrait + 'static>(
    db: &DatabaseConnection,
) -> OpFuture<'_, Vec<MigrationState>> {
    Box::pin(async move {
        Ok(M::get_migration_with_status_read_only(db)
            .await?
            .into_iter()
            .map(|migration| MigrationState {
                name: migration.name().to_owned(),
                applied: migration.status() == MigrationStatus::Applied,
            })
            .collect())
    })
}

/// 一个迁移在数据库里的执行状态，按 `MigratorTrait::migrations()` 的顺序排列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationState {
    pub name: String,
    pub applied: bool,
}

/// `SeaOrmPlugin::migrate` 登记的迁移，`start` 时作为 state 发布，服务进程与命令进程都有。
/// `up` 与 `down` 和启动时的自动迁移用同一把 [`MigrationLock`]，与其他进程的迁移串行执行。
pub struct SeaOrmMigrations {
    connection: Arc<DatabaseConnection>,
    lock: MigrationLock,
    ops: MigrationOps,
}

impl SeaOrmMigrations {
    pub(crate) fn new(
        connection: Arc<DatabaseConnection>,
        lock: MigrationLock,
        ops: MigrationOps,
    ) -> Self {
        Self {
            connection,
            lock,
            ops,
        }
    }

    /// 全部迁移及其状态，不改动数据库。
    /// # Errors
    /// 查询失败，或数据库记录了 `migrations()` 里没有的迁移时返回错误。
    pub async fn status(&self) -> Result<Vec<MigrationState>, DbErr> {
        (self.ops.status)(&self.connection).await
    }

    /// 执行最早的 `steps` 个待执行迁移（`None` 为全部），返回本次执行的迁移名。
    /// # Errors
    /// 取锁、迁移或提交失败时返回错误，事务回滚。
    pub async fn up(&self, steps: Option<u32>) -> Result<Vec<String>, DbErr> {
        (self.ops.up)(&self.connection, self.lock.clone(), steps).await
    }

    /// 从最近执行的迁移开始回滚 `steps` 个，返回本次回滚的迁移名，最近的在前。迁移要自己实现 `MigrationTrait::down`。
    /// # Errors
    /// 取锁、回滚或提交失败时返回 [`RollbackError`]，它指出失败的迁移与数据库里已经回滚的迁移。
    pub async fn down(&self, steps: u32) -> Result<Vec<String>, RollbackError> {
        (self.ops.down)(&self.connection, self.lock.clone(), steps).await
    }
}

#[cfg(test)]
mod tests {
    use super::{left_rolled_back, MigrationState};

    fn state(name: &str, applied: bool) -> MigrationState {
        MigrationState {
            name: name.to_owned(),
            applied,
        }
    }

    /// 状态读不出来时，计划过的回滚可能已经隐式提交：结论是未知，不是空列表；什么都没计划时没有可未知的。
    #[test]
    fn an_unreadable_status_after_a_failed_rollback_is_unknown_not_empty() {
        let planned = || vec!["m3_links".to_owned(), "m2_tags".to_owned()];
        let states = vec![state("m2_tags", true), state("m3_links", false)];
        assert_eq!(
            left_rolled_back(planned(), Some(states)),
            (vec!["m3_links".to_owned()], false)
        );
        assert_eq!(left_rolled_back(planned(), None), (Vec::new(), true));
        assert_eq!(left_rolled_back(Vec::new(), None), (Vec::new(), false));
    }
}
