//! 回滚逐个迁移执行：失败时要说出是哪一个迁移，以及数据库里哪些已经回滚。

use super::{take, SerializedMigration};
use sea_orm::DbErr;
use sea_orm_migration::{MigrationStatus, MigratorTrait, MigratorTraitSelf};
use std::fmt::{Display, Formatter};

/// `MigrationTrait::down` 缺省实现返回的文案。sea-orm-migration 没有给它单独的错误类型，只能按文本认。
const NO_DOWN: &str = "We Don't Do That Here";

/// [`SeaOrmMigrations::down`](super::SeaOrmMigrations::down) 的失败。Display 不带 `error` 的原文：它可能含连接串。
#[derive(Debug)]
#[non_exhaustive]
pub struct RollbackError {
    /// 回滚失败的迁移；取锁、读状态或提交阶段失败时为 `None`。
    pub migration: Option<String>,
    /// 失败之后数据库里确实已回滚的迁移，最近执行的在前。PostgreSQL 与 SQLite 的事务整体撤回，这里为空；MySQL 与 TiDB 的 DDL 隐式提交，排在失败迁移之前的回滚不恢复。
    pub rolled_back: Vec<String>,
    /// 失败之后没能读出迁移状态：`rolled_back` 为空不代表没有留下，先用 `migrate status` 确认再重试。
    pub state_unknown: bool,
    pub error: DbErr,
}

impl RollbackError {
    pub(super) fn before_rollback(error: DbErr) -> Self {
        Self {
            migration: None,
            rolled_back: Vec::new(),
            state_unknown: false,
            error,
        }
    }

    /// 失败的迁移没有实现 `MigrationTrait::down`。
    pub fn is_missing_down(&self) -> bool {
        self.migration.is_some() && matches!(&self.error, DbErr::Migration(text) if text == NO_DOWN)
    }
}

impl Display for RollbackError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.migration {
            Some(name) if self.is_missing_down() => write!(
                formatter,
                "migration {name} has no down(); implement MigrationTrait::down for it to roll it back"
            ),
            Some(name) => write!(formatter, "rolling back migration {name} failed"),
            None => formatter.write_str("database migration rollback failed"),
        }
    }
}

impl std::error::Error for RollbackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// 回滚被打断时锁内知道的事实；数据库里实际留下什么要在事务结束后再读。
pub(crate) struct Interrupted {
    pub(crate) planned: Vec<String>,
    pub(crate) migration: Option<String>,
    pub(crate) error: DbErr,
}

impl SerializedMigration {
    /// 返回本次回滚的迁移名，顺序与 SeaORM 回滚顺序一致：最近执行的在前。
    pub(crate) async fn roll_back<M: MigratorTrait>(
        self,
        steps: u32,
    ) -> Result<Vec<String>, Interrupted> {
        let planned = match self.planned::<M>(MigrationStatus::Applied).await {
            Ok(names) => take(names.into_iter().rev().collect(), Some(steps)),
            Err(error) => {
                let error = self.give_up(error).await;
                return Err(Interrupted {
                    planned: Vec::new(),
                    migration: None,
                    error,
                });
            }
        };
        // `M::down(steps)` 的错误不带迁移名，一次回滚一个才知道失败的是哪一个。
        let mut failed = None;
        for name in &planned {
            if let Err(error) = M::down(&self.transaction, Some(1)).await {
                failed = Some((name.clone(), error));
                break;
            }
        }
        let (migration, error) = match failed {
            Some((name, error)) => (Some(name), self.give_up(error).await),
            None => match self.finish(Ok(())).await {
                Ok(()) => return Ok(planned),
                Err(error) => (None, error),
            },
        };
        Err(Interrupted {
            planned,
            migration,
            error,
        })
    }

    /// 运行期聚合迁移器的逐个回滚，语义与 [`Self::roll_back`] 一致。
    pub(crate) async fn roll_back_self<M: MigratorTraitSelf>(
        self,
        migrator: &M,
        steps: u32,
    ) -> Result<Vec<String>, Interrupted> {
        let planned = match self.planned_self(migrator, MigrationStatus::Applied).await {
            Ok(names) => take(names.into_iter().rev().collect(), Some(steps)),
            Err(error) => {
                let error = self.give_up(error).await;
                return Err(Interrupted {
                    planned: Vec::new(),
                    migration: None,
                    error,
                });
            }
        };
        let mut failed = None;
        for name in &planned {
            if let Err(error) = migrator.down(&self.transaction, Some(1)).await {
                failed = Some((name.clone(), error));
                break;
            }
        }
        let (migration, error) = match failed {
            Some((name, error)) => (Some(name), self.give_up(error).await),
            None => match self.finish(Ok(())).await {
                Ok(()) => return Ok(planned),
                Err(error) => (None, error),
            },
        };
        Err(Interrupted {
            planned,
            migration,
            error,
        })
    }
}
