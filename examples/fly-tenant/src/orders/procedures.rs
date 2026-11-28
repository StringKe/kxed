//! 订单的数据方法都是 procedure：Fly 的 `Orders` 经 `procedures()` 槽位按名字调用，`/_rpc` 与进程内 `ctx.call` 走同一条流水线。
//! 租户与创建者只取自调用身份；改、删与恢复的记录级规则在 `OrderPolicy`，写语句里的 `row_rule` 子查询是同一条规则的最后一道防线。

use super::board::announce;
use super::entity::{self as order};
use super::form::{MAX_AMOUNT, MAX_REFERENCE_CHARS, MAX_TITLE_CHARS};
use super::store::{self, Draft, Scope, Store};
use kxed::plugins::livecell::fly::seaorm::account::tables::user;
use kxed::plugins::livecell::fly::{ResourceError, ResourceErrorKind};
use kxed::plugins::livecell::Viewer;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use kxed::plugins::seaorm::{AppCtxList, Found, ListSpec};
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use std::collections::HashMap;

/// 引用号与标题搜索服务顶栏全局搜索；回收站与列表共用同一个 query，由 `trashed` 区分。
const ORDER_LIST: ListSpec = ListSpec::new()
    .sort(&["reference", "amount"])
    .search(&["reference", "title"])
    .with_trashed("orders.restore");

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    pub id: i64,
    pub tenant: String,
    pub reference: String,
    pub title: String,
    pub amount: i64,
    pub shipped: bool,
    pub created_by: i64,
    pub owner: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct NewOrder {
    #[garde(length(chars, min = 1, max = MAX_REFERENCE_CHARS), pattern(r"^[A-Za-z0-9_\-]+$"))]
    pub reference: String,
    #[garde(length(chars, min = 1, max = MAX_TITLE_CHARS), custom(not_blank))]
    pub title: String,
    #[garde(range(min = 0, max = MAX_AMOUNT))]
    pub amount: i64,
}

/// 引用号只在新建时写入，修改表单带上的 `reference` 不读。
#[derive(Debug, Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct OrderEdit {
    #[garde(length(chars, min = 1, max = MAX_TITLE_CHARS), custom(not_blank))]
    pub title: String,
    #[garde(range(min = 0, max = MAX_AMOUNT))]
    pub amount: i64,
}

fn not_blank(value: &str, _: &()) -> garde::Result {
    match value.trim().is_empty() {
        true => Err(garde::Error::new("must not be blank")),
        false => Ok(()),
    }
}

struct Session {
    store: Store,
    viewer: Viewer,
    scope: Scope,
}

/// 调用身份换算成 viewer 后，租户与成员角色每次从成员表重读。
async fn session(ctx: &AppCtx) -> Result<Session, AppErr> {
    let viewer = ctx.viewer()?;
    let accounts = ctx.fly_accounts()?;
    let scope = store::scope(&accounts, &viewer)
        .await
        .map_err(app_err)?
        .ok_or_else(AppErr::forbidden)?;
    let store = Store::new(ctx.db()?.as_ref().clone(), accounts).map_err(app_err)?;
    Ok(Session {
        store,
        viewer,
        scope,
    })
}

/// Store 的失败按种类换成 `AppErr`：页面再按 `into_resource_error` 的同一口径换回，种类不变。
fn app_err(error: ResourceError) -> AppErr {
    let message = error.message().to_owned();
    match error.kind() {
        ResourceErrorKind::NotFound => AppErr::not_found(),
        ResourceErrorKind::Denied => AppErr::forbidden(),
        ResourceErrorKind::Invalid => AppErr::unprocessable(message),
        ResourceErrorKind::Conflict => AppErr::conflict(message).with_code(conflict_code(&error)),
        ResourceErrorKind::Unconfirmed => AppErr::internal(message),
        _ => AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message),
    }
}

fn conflict_code(error: &ResourceError) -> &'static str {
    match error.builtin_message().map(|message| message.key()) {
        Some("order-reference-taken") => "order_reference_taken",
        Some("order-reference-changed") => "order_reference_conflict",
        _ => "order_conflict",
    }
}

/// 条件写入没有命中时区分两种终局：本租户里有这行且它处在写入要求的状态（`deleted`：在回收站里）是无权，否则就是不存在。
async fn refusal(session: &Session, id: i64, deleted: bool, error: ResourceError) -> AppErr {
    if !error.is_not_found() {
        return app_err(error);
    }
    match session.store.row(&session.scope, id).await {
        Ok(Some(row)) if row.deleted == deleted => AppErr::forbidden().with_code("order_denied"),
        Ok(_) => AppErr::not_found(),
        Err(error) => error.into(),
    }
}

/// 回收站里的行能被绑定，但详情、修改与删除只认未删除的行。
pub(super) fn live(order: &order::Model) -> Result<(), AppErr> {
    match order.deleted_at.is_some() {
        true => Err(AppErr::not_found()),
        false => Ok(()),
    }
}

async fn views(ctx: &AppCtx, rows: Vec<order::Model>) -> Result<Vec<OrderView>, AppErr> {
    let ids: Vec<i64> = rows.iter().map(|row| row.created_by).collect();
    let owners: HashMap<i64, String> = user::Entity::find()
        .filter(user::Column::Id.is_in(ids))
        .all(ctx.db()?.as_ref())
        .await?
        .into_iter()
        .map(|owner| (owner.id, owner.display_name))
        .collect();
    Ok(rows
        .into_iter()
        .map(|row| OrderView {
            owner: owners.get(&row.created_by).cloned().unwrap_or_default(),
            id: row.id,
            tenant: row.tenant_id,
            reference: row.reference,
            title: row.title,
            amount: row.amount,
            shipped: row.shipped_at.is_some(),
            created_by: row.created_by,
        })
        .collect())
}

fn parse_shipped(raw: Value) -> Result<bool, AppErr> {
    match raw {
        Value::Bool(flag) => Ok(flag),
        Value::String(text) => match text.as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(AppErr::unprocessable(
                "shipped filter must be true or false",
            )),
        },
        _ => Err(AppErr::unprocessable(
            "shipped filter must be true or false",
        )),
    }
}

/// 订单列表、回收站（`trashed`）与顶栏搜索（`search`）：租户与回收站范围由 `RouteBinding` 的列表查询给出。
#[query(name = "orders.list", role = ["admin", "member"])]
pub(super) async fn list_orders(
    ctx: &AppCtx,
    mut input: ListInput,
) -> Result<Collection<OrderView>, AppErr> {
    let shipped = match input.filters.remove("shipped") {
        Some(value) => Some(parse_shipped(
            serde_json::to_value(value)
                .map_err(|_| AppErr::unprocessable("shipped filter is invalid"))?,
        )?),
        None => None,
    };
    let page = super::binding::with_shipped_filter(
        shipped,
        ctx.list::<order::Entity>(&input, &ORDER_LIST),
    )
    .await?;
    Ok(Collection {
        data: views(ctx, page.data).await?,
        meta: page.meta,
        links: page.links,
    })
}

#[query(name = "orders.find", role = ["admin", "member"], can = "view")]
pub(super) async fn find_order(
    ctx: &AppCtx,
    found: Found<order::Entity>,
) -> Result<OrderView, AppErr> {
    live(&found)?;
    views(ctx, vec![found.0])
        .await?
        .pop()
        .ok_or_else(AppErr::not_found)
}

/// `reference` 是业务幂等键：同一个人用同样内容重提一次拿回原来的 id，不写第二行。
#[mutation(name = "orders.create", role = ["admin", "member"])]
pub(super) async fn create_order(ctx: &AppCtx, input: NewOrder) -> Result<i64, AppErr> {
    let session = session(ctx).await?;
    let draft = Draft {
        reference: input.reference.trim().to_owned(),
        title: input.title.trim().to_owned(),
        amount: input.amount,
    };
    let id = session
        .store
        .create(&session.viewer, &session.scope, &draft)
        .await
        .map_err(app_err)?;
    announce(ctx, &session.scope.tenant).await;
    Ok(id)
}

#[mutation(name = "orders.update", role = ["admin", "member"], can = "update")]
pub(super) async fn update_order(
    ctx: &AppCtx,
    found: Found<order::Entity>,
    input: OrderEdit,
) -> Result<(), AppErr> {
    live(&found)?;
    let session = session(ctx).await?;
    let draft = Draft {
        reference: found.reference.clone(),
        title: input.title.trim().to_owned(),
        amount: input.amount,
    };
    match session
        .store
        .update(&session.viewer, found.id, &draft)
        .await
    {
        Ok(()) => Ok(()),
        Err(error) => Err(refusal(&session, found.id, false, error).await),
    }
}

#[mutation(name = "orders.delete", role = ["admin", "member"], can = "delete")]
pub(super) async fn delete_order(ctx: &AppCtx, found: Found<order::Entity>) -> Result<(), AppErr> {
    live(&found)?;
    let session = session(ctx).await?;
    match session.store.delete(&session.viewer, found.id).await {
        Ok(()) => Ok(()),
        Err(error) => Err(refusal(&session, found.id, false, error).await),
    }
}

#[mutation(name = "orders.restore", role = ["admin", "member"], can = "restore")]
pub(super) async fn restore_order(ctx: &AppCtx, found: Found<order::Entity>) -> Result<(), AppErr> {
    let session = session(ctx).await?;
    match session.store.restore(&session.viewer, found.id).await {
        Ok(()) => Ok(()),
        Err(error) => Err(refusal(&session, found.id, true, error).await),
    }
}
