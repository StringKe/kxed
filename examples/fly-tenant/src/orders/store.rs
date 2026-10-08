//! 订单的数据访问。每条查询、计数与写入都带租户条件；改与删经 `SeaOrmStore` 的 `DataScope` 另带
//! 「创建者本人或本租户 admin」条件，admin 判定是写语句里的子查询，先查权限再写的中间窗口里成员关系被撤销，
//! 写入也不会越权落地。

use super::entity::{self as order, Column};
use crate::db::Db;
use kxed::plugins::livecell::fly::seaorm::account::tables::{membership, user};
use kxed::plugins::livecell::fly::seaorm::{
    ColumnRule, DataScope, SeaOrmAccountService, SeaOrmStore, StoreError,
};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::Viewer;
use kxed::plugins::seaorm::sea_orm::sea_query::{Expr, Query};
use kxed::plugins::seaorm::sea_orm::{
    ColumnTrait, Condition, DbErr, EntityTrait, ExprTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, SqlErr,
};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

/// 本次请求的可信身份：用户与租户来自认证 session，角色每次从成员表重新读取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub user: i64,
    pub tenant: String,
    pub admin: bool,
}

pub struct Draft {
    pub reference: String,
    pub title: String,
    pub amount: i64,
}

pub fn failed(error: DbErr) -> ResourceError {
    kxed::tracing::warn!(%error, "orders query failed");
    ResourceError::failed("Orders are temporarily unavailable")
}

pub async fn scope(
    accounts: &SeaOrmAccountService,
    viewer: &Viewer,
) -> Result<Option<Scope>, ResourceError> {
    let (Some(user), Some(tenant)) = (
        viewer
            .subject()
            .and_then(|subject| subject.parse::<i64>().ok()),
        viewer.tenant(),
    ) else {
        return Ok(None);
    };
    let role = accounts.role(user, tenant).await.map_err(|error| {
        kxed::tracing::warn!(%error, "orders membership lookup failed");
        ResourceError::failed("Orders are temporarily unavailable")
    })?;
    Ok(role.map(|role| Scope {
        user,
        tenant: tenant.to_owned(),
        admin: role == "admin",
    }))
}

async fn required(
    accounts: &SeaOrmAccountService,
    viewer: &Viewer,
) -> Result<Scope, ResourceError> {
    scope(accounts, viewer)
        .await?
        .ok_or_else(|| ResourceError::denied("Select a tenant you belong to"))
}

/// 本人创建的行，或本租户 admin 可写的行；admin 身份在写语句执行时重新判定。
fn row_rule(user: i64) -> Condition {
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

/// 新建固定租户与创建者；改删在租户条件上再加 `row_rule`。两者都经 scope resolver 每次重读成员角色。
#[derive(Clone)]
pub struct Store {
    db: Db,
    create: SeaOrmStore<order::Entity>,
    write: SeaOrmStore<order::Entity>,
}

impl Store {
    pub fn new(db: Db, accounts: Arc<SeaOrmAccountService>) -> Result<Self, ResourceError> {
        let columns = || {
            [
                ColumnRule::new(Column::Reference).create_only(),
                ColumnRule::new(Column::Title).writable(),
                ColumnRule::new(Column::Amount).writable(),
            ]
        };
        let project = |model: &order::Model| record(model.clone(), None);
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
        )?;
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
        )?;
        Ok(Self { db, create, write })
    }

    pub async fn page(
        &self,
        scope: &Scope,
        offset: u64,
        limit: u32,
    ) -> Result<(Vec<Value>, u64), DbErr> {
        let tenant = order::Entity::find().filter(Column::TenantId.eq(scope.tenant.as_str()));
        let total = tenant.clone().count(&self.db).await?;
        let rows = tenant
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

    pub async fn find(&self, scope: &Scope, id: i64) -> Result<Option<Value>, DbErr> {
        let found = order::Entity::find_by_id(id)
            .filter(Column::TenantId.eq(scope.tenant.as_str()))
            .find_also_related(user::Entity)
            .one(&self.db)
            .await?;
        Ok(found.map(|(order, owner)| record(order, owner)))
    }

    /// 行存在于本租户时返回创建者；别的租户的行与不存在的行同样返回 `None`，不泄露存在性。
    pub async fn creator(&self, scope: &Scope, id: i64) -> Result<Option<i64>, DbErr> {
        order::Entity::find_by_id(id)
            .filter(Column::TenantId.eq(scope.tenant.as_str()))
            .select_only()
            .column(Column::CreatedBy)
            .into_tuple::<i64>()
            .one(&self.db)
            .await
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
        let existing = order::Entity::find()
            .filter(Column::TenantId.eq(scope.tenant.as_str()))
            .filter(Column::Reference.eq(draft.reference.as_str()))
            .one(&self.db)
            .await
            .map_err(failed)?;
        match existing {
            Some(row)
                if row.created_by == scope.user
                    && row.title == draft.title
                    && row.amount == draft.amount =>
            {
                Ok(row.id)
            }
            Some(_) => Err(ResourceError::conflict("Order reference is already used")),
            None => {
                kxed::tracing::warn!(%error, "order reference conflicted but no row matched");
                Err(ResourceError::conflict(
                    "Order reference changed concurrently; retry",
                ))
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
        self.write
            .update(viewer, id, &data)
            .await
            .map_err(ResourceError::from)
    }

    pub async fn delete(&self, viewer: &Viewer, id: i64) -> Result<(), ResourceError> {
        self.write
            .delete(viewer, id)
            .await
            .map_err(ResourceError::from)
    }
}
