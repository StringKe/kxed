//! `TenantInsert` 与 `TenantInsertMany` 共用的冲突处理：带租户条件的 DO UPDATE、按后端换写法，以及冲突结局到 `AppErr` 的映射。

use super::TenantScoped;
use kxed_core::{AppErr, StatusCode};
use sea_orm::sea_query::{self, Expr, Func, IntoIden, OnConflict};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DbBackend, DbErr, EntityTrait, IdenStatic, Iterable,
    Value,
};

/// 与 core 把唯一约束冲突映射成的码相同：冲突处理跳过的写入与没有冲突处理时撞上唯一约束是同一个结论。
const UNIQUE_VIOLATION: &str = "database_unique_violation";
/// 与 core 给 `DbErr::BackendNotSupported` 的码相同：按 code 写的告警不必区分是 SeaORM 还是这里拒绝的。
const BACKEND_UNSUPPORTED: &str = "database_backend_unsupported";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Clause {
    Absent,
    Nothing,
    Update,
}

/// 构造时取得的租户，以及语句带了哪种冲突处理。DO UPDATE 的写法要到执行时按后端选定，`keyed` 是 MySQL 与 TiDB 的那一份。
pub(super) struct Conflict {
    tenant: Condition,
    pub(super) clause: Clause,
    keyed: Option<OnConflict>,
}

impl Conflict {
    pub(super) fn new<E: TenantScoped>(value: Value) -> Self {
        Self {
            tenant: Condition::all().add(E::TENANT.eq(value)),
            clause: Clause::Absent,
            keyed: None,
        }
    }

    pub(super) fn nothing(self) -> Self {
        Self {
            clause: Clause::Nothing,
            keyed: None,
            ..self
        }
    }

    pub(super) fn update<E: TenantScoped>(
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
        let mut keyed = OnConflict::new();
        keyed.values(
            columns
                .iter()
                .map(|&column| (column, own_or_kept(E::TENANT, column))),
        );
        let mut on_conflict = OnConflict::columns(target);
        on_conflict
            .update_columns(columns)
            .action_cond_where(self.tenant.clone());
        let conflict = Self {
            clause: Clause::Update,
            keyed: Some(keyed),
            ..self
        };
        Ok((conflict, on_conflict))
    }

    /// MySQL 的 ON DUPLICATE KEY UPDATE 不能带 WHERE，sea-query 会静默丢掉租户条件，那里换成逐列带条件的 `keyed`。
    /// 只看后端不看 `support_returning`：打开 `mariadb-use-returning` 的 MySql 连接同样丢条件。
    pub(super) fn keyed(&self, backend: DbBackend) -> Option<OnConflict> {
        match backend {
            DbBackend::MySql => self.keyed.clone(),
            _ => None,
        }
    }

    /// RETURNING 拿到 0 行时 SeaORM 报「找不到写入的行」，即冲突处理跳过了这一行。
    pub(super) fn returned<E: EntityTrait>(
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

/// 冲突行的租户列等于这次插入的租户时取新值，否则写回原值。租户列不在更新列里，逐列赋值时这个条件不变。
/// 新值用 MySQL 8.0.20 起弃用的 `VALUES(col)` 取：TiDB v8.5 不支持行别名 `AS new`，两者共用 MySql 后端分不开。
fn own_or_kept(tenant: impl IntoIden, column: impl IntoIden) -> Expr {
    let (tenant, column) = (tenant.into_iden(), column.into_iden());
    let inserted = |iden: sea_query::DynIden| Expr::from(Func::cust("VALUES").arg(Expr::col(iden)));
    let own = sea_query::ExprTrait::eq(Expr::col(tenant.clone()), inserted(tenant));
    Expr::case(own, inserted(column.clone()))
        .finally(Expr::col(column))
        .into()
}

pub(super) const SINGLE_READ_BACK: &str = "with a conflict clause the read-back by primary key cannot tell the inserted row from the existing one; inside ctx.transaction, check whether the primary key exists with find_by_id first, or insert without a conflict clause and match the 409";
pub(super) const MANY_RETURNING: &str =
    "a batch needs RETURNING; call exec and read the rows back with find";

/// 没有 RETURNING 的后端（MySQL 与 TiDB）上拒绝，不发出语句；`hint` 是给开发者的改法。
/// MySql 后端带冲突处理时也拒绝：打开 `mariadb-use-returning` 的连接返回的冲突行可能是别的租户写回的原值。
pub(super) fn returning<E: EntityTrait>(
    db: &impl ConnectionTrait,
    clause: Clause,
    hint: &str,
) -> Result<(), AppErr> {
    let backend = db.get_database_backend();
    if unavailable(backend, db.support_returning(), clause) {
        return Err(unsupported::<E>(backend, hint));
    }
    Ok(())
}

pub(super) fn unavailable(backend: DbBackend, support_returning: bool, clause: Clause) -> bool {
    !support_returning || (backend == DbBackend::MySql && clause != Clause::Absent)
}

pub(super) fn unsupported<E: EntityTrait>(backend: DbBackend, hint: &str) -> AppErr {
    let table = E::default().table_name();
    AppErr::wiring(format!(
        "exec_with_returning on {table} is not available on {backend:?}: {hint}"
    ))
    .with_code(BACKEND_UNSUPPORTED)
}

/// `RecordNotInserted` 只出现在带冲突处理的语句上：没有冲突处理的插入要么写入，要么撞上唯一约束。
pub(super) fn settled<E: EntityTrait, T>(result: Result<T, DbErr>) -> Result<T, AppErr> {
    match result {
        Err(DbErr::RecordNotInserted) => Err(conflicted::<E>()),
        result => Ok(result?),
    }
}

pub(super) fn conflicted<E: EntityTrait>() -> AppErr {
    tracing::debug!(
        table = E::default().table_name(),
        "the conflict clause skipped the insert"
    );
    let message = "record conflicts with an existing record";
    AppErr::new(StatusCode::CONFLICT, message).with_code(UNIQUE_VIOLATION)
}

pub(super) fn nothing<E: EntityTrait>() -> OnConflict {
    let keys = <E::PrimaryKey as Iterable>::iter();
    let mut on_conflict = OnConflict::columns(keys.clone());
    on_conflict.do_nothing_on(keys);
    on_conflict
}
