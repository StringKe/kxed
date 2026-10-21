//! `#[tenant]` 实体 `Entity::insert` 与 `insert_many` 的返回值：只开放执行与带租户条件的冲突处理，
//! 返回后不能再追加 SeaORM 的 `on_conflict`，否则 DO UPDATE 会改写别的租户的冲突行。

use super::TenantScoped;
use crate::AsConnection;
use kxed_core::{AppErr, StatusCode};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbBackend, DbErr, EntityTrait,
    IdenStatic, Insert, InsertMany, InsertManyResult, InsertResult, IntoActiveModel, Iterable,
    Value,
};

type Column<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Column;
type ModelOf<A> = <<A as ActiveModelTrait>::Entity as EntityTrait>::Model;

/// 与 core 把唯一约束冲突映射成的码相同：冲突处理跳过的写入与没有冲突处理时撞上唯一约束是同一个结论。
const UNIQUE_VIOLATION: &str = "database_unique_violation";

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

    /// 与 `target` 冲突时更新 `columns`，DO UPDATE 带租户条件，冲突行属于别的租户时不写入。
    /// `columns` 含租户列或两组列有一组为空时 500；MySQL 与 TiDB 没有带条件的 DO UPDATE，执行时 500，不发出语句。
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
    /// MySQL 与 TiDB 的连接开着 `CLIENT_FOUND_ROWS`，`on_conflict_do_nothing` 的冲突报 1 行，这里返回成功。
    pub async fn exec<'a, C>(self, db: &'a C) -> Result<InsertResult<A>, AppErr>
    where
        C: AsConnection,
        A: 'a,
    {
        let db = db.as_connection();
        self.conflict.admit::<A::Entity>(db)?;
        settled::<A::Entity, _>(self.insert.exec(db).await)
    }

    /// 返回写入的行数；`on_conflict_update` 的冲突行属于别的租户时是 0，MySQL 与 TiDB 上 `on_conflict_do_nothing` 的冲突是 1。
    pub async fn exec_without_returning<'a, C>(self, db: &'a C) -> Result<u64, AppErr>
    where
        C: AsConnection,
        A: 'a,
    {
        let db = db.as_connection();
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec_without_returning(db).await?)
    }

    /// 冲突处理跳过了这一行时同 [`Self::exec`]。没有 RETURNING 的 MySQL 与 TiDB 按主键回读，冲突时读到的是已有的行，
    /// 分不清是不是这次写入的，所以带冲突处理时 500，不发出语句。
    pub async fn exec_with_returning<'a, C>(self, db: &'a C) -> Result<ModelOf<A>, AppErr>
    where
        ModelOf<A>: IntoActiveModel<A>,
        C: AsConnection,
        A: 'a,
    {
        let db = db.as_connection();
        self.conflict.admit::<A::Entity>(db)?;
        if self.conflict.clause != Clause::Absent {
            returning::<A::Entity>(db, SINGLE_READ_BACK)?;
        }
        let returned = self.insert.exec_with_returning(db).await;
        self.conflict.returned::<A::Entity>(returned)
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
        self.conflict.admit::<A::Entity>(db)?;
        settled::<A::Entity, _>(self.insert.exec(db).await)
    }

    pub async fn exec_without_returning(self, db: &impl AsConnection) -> Result<u64, AppErr> {
        let db = db.as_connection();
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec_without_returning(db).await?)
    }

    /// 返回写入的行；冲突处理跳过了全部行时同 [`TenantInsert::exec`]。MySQL 与 TiDB 没有 RETURNING，500，不发出语句。
    pub async fn exec_with_returning(
        self,
        db: &impl AsConnection,
    ) -> Result<Vec<ModelOf<A>>, AppErr>
    where
        ModelOf<A>: IntoActiveModel<A>,
    {
        let db = db.as_connection();
        self.conflict.admit::<A::Entity>(db)?;
        returning::<A::Entity>(db, MANY_RETURNING)?;
        let skipped = !self.empty && self.conflict.clause != Clause::Absent;
        match self.insert.exec_with_returning(db).await? {
            rows if rows.is_empty() && skipped => Err(conflicted::<A::Entity>()),
            rows => Ok(rows),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    Absent,
    Nothing,
    Update,
}

/// 构造时取得的租户，以及语句带了哪种冲突处理：DO UPDATE 只能在执行时按后端判定能否发出。
struct Conflict {
    tenant: Condition,
    clause: Clause,
}

impl Conflict {
    fn new<E: TenantScoped>(value: Value) -> Self {
        Self {
            tenant: Condition::all().add(E::TENANT.eq(value)),
            clause: Clause::Absent,
        }
    }

    fn nothing(self) -> Self {
        Self {
            clause: Clause::Nothing,
            ..self
        }
    }

    fn update<E: TenantScoped>(
        self,
        target: impl IntoIterator<Item = E::Column>,
        columns: impl IntoIterator<Item = E::Column>,
    ) -> Result<(Self, OnConflict), AppErr> {
        let (target, columns): (Vec<_>, Vec<_>) =
            (target.into_iter().collect(), columns.into_iter().collect());
        let table = E::default().table_name();
        let name = E::TENANT.as_str();
        if target.is_empty() || columns.is_empty() {
            return Err(AppErr::wiring(format!(
                "on_conflict_update on {table} needs a conflict target and at least one column to update"
            )));
        }
        if columns.iter().any(|column| column.as_str() == name) {
            return Err(AppErr::wiring(format!(
                "on_conflict_update on {table} does not accept an update of tenant column {name}"
            )));
        }
        let mut on_conflict = OnConflict::columns(target);
        on_conflict
            .update_columns(columns)
            .action_cond_where(self.tenant.clone());
        let conflict = Self {
            clause: Clause::Update,
            ..self
        };
        Ok((conflict, on_conflict))
    }

    /// MySQL 的 ON DUPLICATE KEY UPDATE 不能带 WHERE，sea-query 会静默丢掉租户条件，只能拒绝。
    fn admit<E: EntityTrait>(&self, db: &impl ConnectionTrait) -> Result<(), AppErr> {
        if self.clause == Clause::Update && db.get_database_backend() == DbBackend::MySql {
            return Err(AppErr::wiring(format!(
                "on_conflict_update on {} is not available on MySQL and TiDB: ON DUPLICATE KEY UPDATE cannot carry the tenant condition",
                E::default().table_name()
            )));
        }
        Ok(())
    }

    /// RETURNING 拿到 0 行时 SeaORM 报「找不到写入的行」，即冲突处理跳过了这一行。
    fn returned<E: EntityTrait>(
        &self,
        returned: Result<E::Model, DbErr>,
    ) -> Result<E::Model, AppErr> {
        match returned {
            Err(DbErr::RecordNotFound(_)) if self.clause != Clause::Absent => {
                Err(conflicted::<E>())
            }
            returned => settled::<E, _>(returned),
        }
    }
}

const SINGLE_READ_BACK: &str = "with a conflict clause the read-back by primary key cannot tell the inserted row from the existing one; check whether the primary key exists with find_by_id first, or insert without a conflict clause and match the 409";
pub(super) const MANY_RETURNING: &str =
    "a batch needs RETURNING; call exec and read the rows back with find";

/// 没有 RETURNING 的后端（MySQL 与 TiDB）上拒绝，不发出语句；`hint` 是给开发者的改法。
pub(super) fn returning<E: EntityTrait>(
    db: &impl ConnectionTrait,
    hint: &str,
) -> Result<(), AppErr> {
    if db.support_returning() {
        return Ok(());
    }
    Err(AppErr::wiring(format!(
        "exec_with_returning on {} is not available on {:?}: {hint}",
        E::default().table_name(),
        db.get_database_backend()
    )))
}

/// `RecordNotInserted` 只出现在带冲突处理的语句上：没有冲突处理的插入要么写入，要么撞上唯一约束。
fn settled<E: EntityTrait, T>(result: Result<T, DbErr>) -> Result<T, AppErr> {
    match result {
        Err(DbErr::RecordNotInserted) => Err(conflicted::<E>()),
        result => Ok(result?),
    }
}

fn conflicted<E: EntityTrait>() -> AppErr {
    tracing::debug!(
        table = E::default().table_name(),
        "the conflict clause skipped the insert"
    );
    let message = "record conflicts with an existing record";
    AppErr::new(StatusCode::CONFLICT, message).with_code(UNIQUE_VIOLATION)
}

fn nothing<E: EntityTrait>() -> OnConflict {
    let keys = <E::PrimaryKey as Iterable>::iter();
    let mut on_conflict = OnConflict::columns(keys.clone());
    on_conflict.do_nothing_on(keys);
    on_conflict
}
