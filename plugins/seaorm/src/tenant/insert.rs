//! `#[tenant]` 实体 `Entity::insert` 与 `insert_many` 的返回值：只开放执行与带租户条件的冲突处理，
//! 返回后不能再追加 SeaORM 的 `on_conflict`，否则 DO UPDATE 会改写别的租户的冲突行。

use super::conflict::{
    conflicted, nothing, returning, settled, Clause, Conflict, MANY_RETURNING, SINGLE_READ_BACK,
};
use super::TenantScoped;
use crate::AsConnection;
use kxed_core::AppErr;
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DbBackend, EntityTrait, Insert, InsertMany,
    InsertManyResult, InsertResult, IntoActiveModel, Value,
};

type Column<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Column;
type ModelOf<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Model;

/// `Entity::insert(&ctx, model)?` 的返回值，租户列已写成当前租户。
#[must_use = "the insert is not sent until one of the exec methods is awaited"]
pub struct TenantInsert<A: ActiveModelTrait> {
    insert: Insert<A>,
    conflict: Conflict,
}

/// `Entity::insert_many(&ctx, models)?` 的返回值，每一行的租户列已写成当前租户。
#[must_use = "the insert is not sent until one of the exec methods is awaited"]
pub struct TenantInsertMany<A: ActiveModelTrait> {
    insert: InsertMany<A>,
    conflict: Conflict,
    empty: bool,
}

impl<A> TenantInsert<A>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    pub(crate) fn new(insert: Insert<A>, tenant: Value) -> Self {
        let conflict = Conflict::new::<A::Entity>(tenant);
        Self { insert, conflict }
    }

    /// 与 `target` 冲突时更新 `columns`，冲突行属于别的租户时不改写；`columns` 含租户列或两组列有一组为空时 500。
    /// MySQL 与 TiDB 的 ON DUPLICATE KEY UPDATE 带不了 WHERE，每个更新列按冲突行的租户取新值或原值，结局见 README「冲突结局」。
    pub fn on_conflict_update(
        self,
        target: impl IntoIterator<Item = Column<A>>,
        columns: impl IntoIterator<Item = Column<A>>,
    ) -> Result<Self, AppErr> {
        let (conflict, on_conflict) = self.conflict.update::<A::Entity>(target, columns)?;
        let insert = self.insert.on_conflict(on_conflict);
        Ok(Self { insert, conflict })
    }

    /// 主键冲突时不写入，与 SeaORM 的 `on_conflict_do_nothing` 同一条语句，各后端都不改动冲突行。
    pub fn on_conflict_do_nothing(self) -> Self {
        let Self { insert, conflict } = self;
        let insert = insert.on_conflict(nothing::<A::Entity>());
        let conflict = conflict.nothing();
        Self { insert, conflict }
    }

    /// 冲突处理跳过了这一行时是 409 `database_unique_violation`（`Settled`），与 SeaORM `TryInsert` 的 `Conflicted` 对应。
    /// MySQL 与 TiDB 的连接开着 `CLIENT_FOUND_ROWS`，跳过的冲突行也报 1 行，这里返回成功。
    pub async fn exec<'a, C>(self, db: &'a C) -> Result<InsertResult<A>, AppErr>
    where
        C: AsConnection,
        A: 'a,
    {
        let db = db.as_connection();
        let (insert, _) = self.statement(db.get_database_backend());
        settled::<A::Entity, _>(insert.exec(db).await)
    }

    /// 返回写入的行数；PostgreSQL 与 SQLite 上跳过的冲突是 0，MySQL 与 TiDB 上跳过的冲突是 1、更新了冲突行是 2。
    pub async fn exec_without_returning<'a, C>(self, db: &'a C) -> Result<u64, AppErr>
    where
        C: AsConnection,
        A: 'a,
    {
        let db = db.as_connection();
        let (insert, _) = self.statement(db.get_database_backend());
        Ok(insert.exec_without_returning(db).await?)
    }

    /// 冲突处理跳过了这一行时同 [`Self::exec`]。没有 RETURNING 的 MySQL 与 TiDB 按主键回读，冲突时读到的是已有的行，
    /// 分不清是不是这次写入的，所以 MySql 后端带冲突处理时 500 `database_backend_unsupported`，不发出语句。
    pub async fn exec_with_returning<'a, C>(self, db: &'a C) -> Result<ModelOf<A>, AppErr>
    where
        ModelOf<A>: IntoActiveModel<A>,
        C: AsConnection,
        A: 'a,
    {
        let db = db.as_connection();
        if self.conflict.clause != Clause::Absent {
            returning::<A::Entity>(db, self.conflict.clause, SINGLE_READ_BACK)?;
        }
        let (insert, conflict) = self.statement(db.get_database_backend());
        let returned = insert.exec_with_returning(db).await;
        conflict.returned::<A::Entity>(returned)
    }

    pub(super) fn statement(self, backend: DbBackend) -> (Insert<A>, Conflict) {
        let insert = match self.conflict.keyed(backend) {
            Some(keyed) => self.insert.on_conflict(keyed),
            None => self.insert,
        };
        (insert, self.conflict)
    }
}

impl<A> TenantInsertMany<A>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    pub(crate) fn new(insert: InsertMany<A>, tenant: Value, empty: bool) -> Self {
        let conflict = Conflict::new::<A::Entity>(tenant);
        Self {
            insert,
            conflict,
            empty,
        }
    }

    /// 同 [`TenantInsert::on_conflict_update`]，对每一行生效。
    pub fn on_conflict_update(
        self,
        target: impl IntoIterator<Item = Column<A>>,
        columns: impl IntoIterator<Item = Column<A>>,
    ) -> Result<Self, AppErr> {
        let (conflict, on_conflict) = self.conflict.update::<A::Entity>(target, columns)?;
        let insert = self.insert.on_conflict(on_conflict);
        let empty = self.empty;
        Ok(Self {
            insert,
            conflict,
            empty,
        })
    }

    /// 同 [`TenantInsert::on_conflict_do_nothing`]，对每一行生效。
    pub fn on_conflict_do_nothing(self) -> Self {
        let Self {
            insert,
            conflict,
            empty,
        } = self;
        let insert = insert.on_conflict(nothing::<A::Entity>());
        let conflict = conflict.nothing();
        Self {
            insert,
            conflict,
            empty,
        }
    }

    /// 冲突处理跳过了全部行时同 [`TenantInsert::exec`]，写入了其中一部分时返回成功。
    pub async fn exec(self, db: &impl AsConnection) -> Result<InsertManyResult<A>, AppErr> {
        let db = db.as_connection();
        let insert = self.statement(db.get_database_backend());
        settled::<A::Entity, _>(insert.exec(db).await)
    }

    /// 同 [`TenantInsert::exec_without_returning`]，各行的行数相加。
    pub async fn exec_without_returning(self, db: &impl AsConnection) -> Result<u64, AppErr> {
        let db = db.as_connection();
        let insert = self.statement(db.get_database_backend());
        Ok(insert.exec_without_returning(db).await?)
    }

    /// 返回写入的行；冲突处理跳过了全部行时同 [`TenantInsert::exec`]。MySQL 与 TiDB 没有 RETURNING，500 `database_backend_unsupported`，不发出语句。
    pub async fn exec_with_returning(
        self,
        db: &impl AsConnection,
    ) -> Result<Vec<ModelOf<A>>, AppErr>
    where
        ModelOf<A>: IntoActiveModel<A>,
    {
        let db = db.as_connection();
        returning::<A::Entity>(db, self.conflict.clause, MANY_RETURNING)?;
        let skipped = !self.empty && self.conflict.clause != Clause::Absent;
        let insert = self.statement(db.get_database_backend());
        match insert.exec_with_returning(db).await? {
            rows if rows.is_empty() && skipped => Err(conflicted::<A::Entity>()),
            rows => Ok(rows),
        }
    }

    pub(super) fn statement(self, backend: DbBackend) -> InsertMany<A> {
        match self.conflict.keyed(backend) {
            Some(keyed) => self.insert.on_conflict(keyed),
            None => self.insert,
        }
    }
}
