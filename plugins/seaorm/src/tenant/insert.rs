//! `#[tenant]` 实体 `Entity::insert` 与 `insert_many` 的返回值：只开放执行与带租户条件的冲突处理，
//! 返回后不能再追加 SeaORM 的 `on_conflict`，否则 DO UPDATE 会改写别的租户的冲突行。

use super::TenantScoped;
use kxed_core::AppErr;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveModelTrait, Condition, ConnectionTrait, DbBackend, EntityTrait, IdenStatic, Insert,
    InsertMany, InsertManyResult, InsertResult, IntoActiveModel, Iterable,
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
}

impl<A> TenantInsert<A>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    pub(crate) fn new(insert: Insert<A>, tenant: Condition) -> Self {
        let conflict = Conflict::new(tenant);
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
        let conflict = Conflict::new(conflict.tenant);
        Self { insert, conflict }
    }

    pub async fn exec<'a, C>(self, db: &'a C) -> Result<InsertResult<A>, AppErr>
    where
        C: ConnectionTrait,
        A: 'a,
    {
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec(db).await?)
    }

    /// 返回写入的行数；`on_conflict_update` 的冲突行属于别的租户时是 0。
    pub async fn exec_without_returning<'a, C>(self, db: &'a C) -> Result<u64, AppErr>
    where
        C: ConnectionTrait,
        A: 'a,
    {
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec_without_returning(db).await?)
    }

    pub async fn exec_with_returning<'a, C>(self, db: &'a C) -> Result<ModelOf<A>, AppErr>
    where
        ModelOf<A>: IntoActiveModel<A>,
        C: ConnectionTrait,
        A: 'a,
    {
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec_with_returning(db).await?)
    }
}

impl<A> TenantInsertMany<A>
where
    A: ActiveModelTrait,
    A::Entity: TenantScoped,
{
    pub(crate) fn new(insert: InsertMany<A>, tenant: Condition) -> Self {
        let conflict = Conflict::new(tenant);
        Self { insert, conflict }
    }

    /// 同 [`TenantInsert::on_conflict_update`]，对每一行生效。
    pub fn on_conflict_update(
        self,
        target: impl IntoIterator<Item = Column<A>>,
        columns: impl IntoIterator<Item = Column<A>>,
    ) -> Result<Self, AppErr> {
        let (conflict, on_conflict) = self.conflict.update::<A::Entity>(target, columns)?;
        let insert = self.insert.on_conflict(on_conflict);
        Ok(Self { insert, conflict })
    }

    /// 同 [`TenantInsert::on_conflict_do_nothing`]，对每一行生效。
    pub fn on_conflict_do_nothing(self) -> Self {
        let Self { insert, conflict } = self;
        let insert = insert.on_conflict(nothing::<A::Entity>());
        let conflict = Conflict::new(conflict.tenant);
        Self { insert, conflict }
    }

    pub async fn exec<C>(self, db: &C) -> Result<InsertManyResult<A>, AppErr>
    where
        C: ConnectionTrait,
    {
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec(db).await?)
    }

    pub async fn exec_without_returning<C>(self, db: &C) -> Result<u64, AppErr>
    where
        C: ConnectionTrait,
    {
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec_without_returning(db).await?)
    }

    pub async fn exec_with_returning<C>(self, db: &C) -> Result<Vec<ModelOf<A>>, AppErr>
    where
        ModelOf<A>: IntoActiveModel<A>,
        C: ConnectionTrait,
    {
        self.conflict.admit::<A::Entity>(db)?;
        Ok(self.insert.exec_with_returning(db).await?)
    }
}

/// 构造时取得的租户条件，以及语句里是否有只能在执行时按后端判定的 DO UPDATE。
struct Conflict {
    tenant: Condition,
    updates: bool,
}

impl Conflict {
    fn new(tenant: Condition) -> Self {
        Self {
            tenant,
            updates: false,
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
            tenant: self.tenant,
            updates: true,
        };
        Ok((conflict, on_conflict))
    }

    /// MySQL 的 ON DUPLICATE KEY UPDATE 不能带 WHERE，sea-query 会静默丢掉租户条件，只能拒绝。
    fn admit<E: EntityTrait>(self, db: &impl ConnectionTrait) -> Result<(), AppErr> {
        if self.updates && db.get_database_backend() == DbBackend::MySql {
            return Err(AppErr::wiring(format!(
                "on_conflict_update on {} is not available on MySQL and TiDB: ON DUPLICATE KEY UPDATE cannot carry the tenant condition",
                E::default().table_name()
            )));
        }
        Ok(())
    }
}

fn nothing<E: EntityTrait>() -> OnConflict {
    let keys = <E::PrimaryKey as Iterable>::iter();
    let mut on_conflict = OnConflict::columns(keys.clone());
    on_conflict.do_nothing_on(keys);
    on_conflict
}
