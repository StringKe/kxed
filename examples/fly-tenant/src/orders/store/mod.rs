//! 订单的数据访问。每条查询、计数与写入都带租户条件；改与删经 `SeaOrmStore` 的 `DataScope` 另带
//! 「创建者本人或本租户 admin」条件，admin 判定是写语句里的子查询，先查权限再写的中间窗口里成员关系被撤销，
//! 写入也不会越权落地。删除是软删除，行进回收站；自写的读取只看未删除的行，恢复经同一个改删 `DataScope`。

mod search;

use super::entity::{self as order, Column};
use crate::db::Db;
use crate::roles::Roles;
use kxed::audit::ActorIdKind;
use kxed::plugins::livecell::fly::account::TenantRoles;
use kxed::plugins::livecell::fly::seaorm::account::tables::{membership, user};
use kxed::plugins::livecell::fly::seaorm::{ColumnRule, DataScope, SeaOrmStore, StoreError};
use kxed::plugins::livecell::fly::{
    into_resource_error, RecordAudit, ResourceError, ResourceErrorKind,
};
use kxed::plugins::livecell::{FlyAccounts, FlyRecordAudit, Viewer};
use kxed::plugins::seaorm::sea_orm::prelude::DateTimeUtc;
use kxed::plugins::seaorm::sea_orm::sea_query::{Expr, Func, Query};
use kxed::plugins::seaorm::sea_orm::{
    ColumnTrait, Condition, DbBackend, DbErr, EntityTrait, ExprTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, Select, SqlErr,
};
use kxed::plugins::seaorm::ErrorCause;
use kxed::serde_json::{json, Value};
use std::sync::Arc;

/// 本次请求的可信身份：用户与租户来自认证 session，角色每次从成员表重新读取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub user: i64,
    pub tenant: String,
    pub admin: bool,
}

/// 本租户订单的汇总读数：订单数、金额合计（整元）与本人创建的订单数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub orders: u64,
    pub amount: i64,
    pub mine: u64,
}

/// 本租户里一行订单的下单人，以及它是否在回收站里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub creator: i64,
    pub deleted: bool,
}

#[derive(Debug)]
pub struct Draft {
    pub reference: String,
    pub title: String,
    pub amount: i64,
}

pub async fn scope(
    accounts: &FlyAccounts,
    viewer: &Viewer,
) -> Result<Option<Scope>, ResourceError> {
    // 只有业务租户的角色能碰订单：运维租户的 `operator` 不在 `Roles` 里，运维租户因此不承载业务数据。
    // `member_role_of` 与 `actor_of` 只认账户所属 guard 的 viewer，有角色时 `actor_of` 就取得这套账户的调用者。
    let role = accounts
        .member_role_of(viewer)
        .await
        .map_err(into_resource_error)?;
    let business = role.filter(|role| {
        Roles::ROLES
            .iter()
            .any(|known| known.name() == role.as_str())
    });
    let (Some(role), Some(tenant)) = (business, viewer.tenant()) else {
        return Ok(None);
    };
    let actor = accounts
        .actor_of(viewer)
        .await
        .map_err(into_resource_error)?;
    Ok(Some(Scope {
        user: actor.id(),
        tenant: tenant.to_owned(),
        admin: role == "admin",
    }))
}

async fn required(accounts: &FlyAccounts, viewer: &Viewer) -> Result<Scope, ResourceError> {
    scope(accounts, viewer)
        .await?
        .ok_or_else(super::tenant_required)
}

fn conflict(key: &'static str) -> ResourceError {
    super::failure(ResourceErrorKind::Conflict, key)
}

/// 本人创建的行，或本租户 admin 可写的行；admin 身份在写语句执行时重新判定。
pub(super) fn row_rule(user: i64) -> Condition {
    let admin = Query::select()
        .expr(Expr::val(1))
        .from(membership::Entity)
        .and_where(Expr::col((membership::Entity, membership::Column::UserId)).eq(user))
        .and_where(
            Expr::col((membership::Entity, membership::Column::TenantId))
                .equals((order::Entity, Column::TenantId)),
        )
        .and_where(Expr::col((membership::Entity, membership::Column::Role)).eq("admin"))
        .to_owned();
    Condition::any()
        .add(Column::CreatedBy.eq(user))
        .add(Expr::exists(admin))
}

fn record(order: order::Model, owner: Option<user::Model>) -> Value {
    json!({
        "id": order.id,
        "reference": order.reference,
        "title": order.title,
        "amount": order.amount,
        "created_by": order.created_by,
        "owner": owner.map(|owner| owner.display_name).unwrap_or_default(),
    })
}

fn tenant(scope: &Scope) -> Select<order::Entity> {
    order::Entity::find().filter(Column::TenantId.eq(scope.tenant.as_str()))
}

fn live(scope: &Scope) -> Select<order::Entity> {
    tenant(scope).filter(Column::DeletedAt.is_null())
}

/// 新建固定租户与创建者；改删与恢复在租户条件上再加 `row_rule`。两者都经 scope resolver 每次重读成员角色。
#[derive(Clone)]
pub struct Store {
    db: Db,
    create: SeaOrmStore<order::Entity>,
    write: SeaOrmStore<order::Entity>,
}

impl Store {
    pub fn new(db: Db, accounts: Arc<FlyAccounts>) -> Result<Self, ResourceError> {
        let columns = || {
            [
                ColumnRule::new(Column::Reference).create_only(),
                ColumnRule::new(Column::Title).writable(),
                ColumnRule::new(Column::Amount).writable(),
            ]
        };
        let project = |model: &order::Model| record(model.clone(), None);
        // 实体的 `*_by_id` 是 i64，与 `audit.actor_id_type` 的缺省 `bigint` 一致。
        let audit: Arc<dyn RecordAudit> = Arc::new(FlyRecordAudit::new(ActorIdKind::BigInt));
        let creator = accounts.clone();
        let create = SeaOrmStore::new(
            db.clone(),
            columns(),
            move |viewer: Viewer| {
                let accounts = creator.clone();
                async move {
                    let scope = required(&accounts, &viewer).await?;
                    Ok(DataScope::tenant(Column::TenantId, scope.tenant)
                        .bind(Column::CreatedBy, scope.user))
                }
            },
            project,
        )?
        .with_audit(audit.clone())?;
        let write = SeaOrmStore::new(
            db.clone(),
            columns(),
            move |viewer: Viewer| {
                let accounts = accounts.clone();
                async move {
                    let scope = required(&accounts, &viewer).await?;
                    Ok(DataScope::tenant(Column::TenantId, scope.tenant)
                        .restrict(row_rule(scope.user)))
                }
            },
            project,
        )?
        .with_audit(audit)?;
        Ok(Self { db, create, write })
    }

    pub async fn page(
        &self,
        scope: &Scope,
        offset: u64,
        limit: u32,
    ) -> Result<(Vec<Value>, u64), ResourceError> {
        self.listing(live(scope), offset, limit).await
    }

    /// 回收站一页，范围与改删的 `row_rule` 相同：成员只看到自己的单，admin 看到本租户全部，看得到的行都能恢复。
    pub async fn deleted_page(
        &self,
        scope: &Scope,
        offset: u64,
        limit: u32,
    ) -> Result<(Vec<Value>, u64), ResourceError> {
        let deleted = tenant(scope).filter(Column::DeletedAt.is_not_null());
        let deleted = if scope.admin {
            deleted
        } else {
            deleted.filter(Column::CreatedBy.eq(scope.user))
        };
        self.listing(deleted, offset, limit).await
    }

    async fn listing(
        &self,
        rows: Select<order::Entity>,
        offset: u64,
        limit: u32,
    ) -> Result<(Vec<Value>, u64), ResourceError> {
        let total = rows.clone().count(&self.db).await?;
        let rows = rows
            .order_by_asc(Column::Id)
            .offset(offset)
            .limit(u64::from(limit))
            .find_also_related(user::Entity)
            .all(&self.db)
            .await?;
        Ok((
            rows.into_iter()
                .map(|(order, owner)| record(order, owner))
                .collect(),
            total,
        ))
    }

    /// 一条聚合查询算出三个读数，不把订单行取进进程。PostgreSQL 与 MySQL 的 `SUM(bigint)` 分别返回 numeric 与 DECIMAL，
    /// 转回整数类型（MySQL 写 `SIGNED`）才能按 i64 解码；没有订单时 `SUM` 是 NULL，按 0 计。
    pub async fn summary(&self, scope: &Scope) -> Result<Summary, DbErr> {
        let integer = match self.db.get_database_backend() {
            DbBackend::MySql => "SIGNED",
            _ => "BIGINT",
        };
        let mine = Expr::case(Column::CreatedBy.eq(scope.user), Expr::val(1));
        let (orders, amount, mine) = live(scope)
            .select_only()
            .expr(Func::count(Expr::col(Column::Id)))
            .expr(Func::cast_as(Func::sum(Expr::col(Column::Amount)), integer))
            .expr(Func::count(mine))
            .into_tuple::<(i64, Option<i64>, i64)>()
            .one(&self.db)
            .await?
            .unwrap_or_default();
        let count = |value: i64| u64::try_from(value).unwrap_or_default();
        Ok(Summary {
            orders: count(orders),
            amount: amount.unwrap_or_default(),
            mine: count(mine),
        })
    }

    pub async fn find(&self, scope: &Scope, id: i64) -> Result<Option<Value>, DbErr> {
        let found = live(scope)
            .filter(Column::Id.eq(id))
            .find_also_related(user::Entity)
            .one(&self.db)
            .await?;
        Ok(found.map(|(order, owner)| record(order, owner)))
    }

    /// 回收站里的行也作答，回收站的行级裁决靠它；别的租户的行与不存在的行同样返回 `None`，不泄露存在性。
    pub async fn row(&self, scope: &Scope, id: i64) -> Result<Option<Row>, DbErr> {
        let found = tenant(scope)
            .filter(Column::Id.eq(id))
            .select_only()
            .column(Column::CreatedBy)
            .column(Column::DeletedAt)
            .into_tuple::<(i64, Option<DateTimeUtc>)>()
            .one(&self.db)
            .await?;
        Ok(found.map(|(creator, deleted_at)| Row {
            creator,
            deleted: deleted_at.is_some(),
        }))
    }

    /// `reference` 是业务幂等键：同一个人用同样内容重提一次（重挂后重放、超时重试）拿回原来的 id，不写第二行。
    pub async fn create(
        &self,
        viewer: &Viewer,
        scope: &Scope,
        draft: &Draft,
    ) -> Result<i64, ResourceError> {
        let data =
            json!({"reference": draft.reference, "title": draft.title, "amount": draft.amount});
        let error = match self.create.create(viewer, &data).await {
            Ok(key) => return Ok(key.0),
            Err(StoreError::Database(error))
                if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))) =>
            {
                error
            }
            Err(error) => return Err(error.into()),
        };
        let existing = tenant(scope)
            .filter(Column::Reference.eq(draft.reference.as_str()))
            .one(&self.db)
            .await?;
        // 回收站里的行仍占着 `reference`，要恢复它才能用，不能当作本次新建的结果返回。
        match existing {
            Some(row)
                if row.deleted_at.is_none()
                    && row.created_by == scope.user
                    && row.title == draft.title
                    && row.amount == draft.amount =>
            {
                Ok(row.id)
            }
            Some(_) => Err(conflict("order-reference-taken")),
            None => {
                let cause = ErrorCause::of(&error);
                kxed::tracing::warn!(
                    kind = cause.kind,
                    code = cause.code.as_deref(),
                    "order reference conflicted but no row matched"
                );
                Err(conflict("order-reference-changed"))
            }
        }
    }

    pub async fn update(
        &self,
        viewer: &Viewer,
        id: i64,
        draft: &Draft,
    ) -> Result<(), ResourceError> {
        let data = json!({"title": draft.title, "amount": draft.amount});
        Ok(self.write.update(viewer, id, &data).await?)
    }

    pub async fn delete(&self, viewer: &Viewer, id: i64) -> Result<(), ResourceError> {
        Ok(self.write.delete(viewer, id).await?)
    }

    pub async fn restore(&self, viewer: &Viewer, id: i64) -> Result<(), ResourceError> {
        Ok(self.write.restore(viewer, id).await?)
    }
}
