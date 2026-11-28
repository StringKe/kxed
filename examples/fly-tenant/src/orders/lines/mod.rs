//! 订单明细：`RelationPages` 经 `Panel::relation` 挂在 `/t/{tenant}/orders/{order}/lines` 下的 HasMany 关联页，每次读写都由 `HasMany`
//! 重新核对上级订单在本租户里、未被删除。能改这张订单的人（创建者本人或本租户 admin）才能增改删明细，其余成员只读。

pub mod entity;

use super::entity as order;
use super::{failure, store, Orders};
use crate::db::Db;
use crate::i18n::MESSAGES;
use entity::Column;
use kxed::audit::ActorIdKind;
use kxed::plugins::livecell::fly::seaorm::{ColumnRule, DataScope, HasMany, SeaOrmStore};
use kxed::plugins::livecell::fly::{
    RecordAudit, RelationPages, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceOperation, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    cell_text, Infolist, NumberColumn, NumberEntry, PageLanguage, Rule, Schema, SharedRecordSource,
    Table, TableState, TextColumn, TextEntry, TextInput, Validator, Viewer,
};
use kxed::plugins::livecell::{FlyAccounts, FlyRecordAudit};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

pub const MAX_ITEM_CHARS: usize = 120;
pub const MAX_QUANTITY: i64 = 10_000;

type Lines = HasMany<order::Entity, entity::Entity>;

/// `read` 的上级订单只要求在本租户里，`write` 另带改删订单的同一条行级条件：增改删明细的语句自己判定创建者或 admin。
#[derive(Clone)]
pub struct OrderLines {
    orders: Orders,
    read: Lines,
    write: Lines,
    order: i64,
}

fn record(line: &entity::Model) -> Value {
    json!({"id": line.id, "item": line.item, "quantity": line.quantity})
}

fn not_found() -> ResourceError {
    failure(ResourceErrorKind::NotFound, "order-line-not-found")
}

async fn trusted(
    accounts: Arc<FlyAccounts>,
    viewer: Viewer,
) -> Result<store::Scope, ResourceError> {
    store::scope(&accounts, &viewer)
        .await?
        .ok_or_else(super::tenant_required)
}

/// 上级订单经 `with_audit` 只取未删除的行，明细按租户隔离，外键由 `HasMany` 固定为路由里的订单。
fn relation(db: &Db, accounts: &Arc<FlyAccounts>, writes: bool) -> Result<Lines, ResourceError> {
    let audit: Arc<dyn RecordAudit> = Arc::new(FlyRecordAudit::new(ActorIdKind::BigInt));
    let owner_accounts = accounts.clone();
    let owners = SeaOrmStore::new(
        db.clone(),
        [],
        move |viewer| {
            let scope = trusted(owner_accounts.clone(), viewer);
            async move {
                let scope = scope.await?;
                let owner = DataScope::tenant(order::Column::TenantId, scope.tenant);
                Ok(match writes {
                    true => owner.restrict(store::row_rule(scope.user)),
                    false => owner,
                })
            }
        },
        |order: &order::Model| json!({"id": order.id}),
    )?
    .with_audit(audit)?;
    let line_accounts = accounts.clone();
    owners.has_many::<entity::Entity, _, _, _>(
        [(order::Column::Id, Column::OrderId)],
        [
            ColumnRule::new(Column::Item).writable(),
            ColumnRule::new(Column::Quantity).writable(),
        ],
        move |viewer| {
            let scope = trusted(line_accounts.clone(), viewer);
            async move { Ok(DataScope::tenant(Column::TenantId, scope.await?.tenant)) }
        },
        record,
    )
}

/// 明细的列表、新建、详情与编辑页注册在 Panel 之外；父订单 ID 每次 mount 从路由解析，factory 只构造 service。
pub fn pages(orders: &Orders, db: &Db) -> Result<RelationPages<i64, OrderLines>, ResourceError> {
    let read = relation(db, &orders.accounts, false)?;
    let write = relation(db, &orders.accounts, true)?;
    let orders = orders.clone();
    Ok(RelationPages::new(
        OrderLines::routes(),
        "order",
        move |order: i64| OrderLines {
            orders: orders.clone(),
            read: read.clone(),
            write: write.clone(),
            order,
        },
    ))
}

fn quantity_of(data: &Value) -> Option<i64> {
    match data.get("quantity")? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// 字段规则在服务端按可信 viewer 重跑一遍，再把数量规整成整数交给 `HasMany`，列类型与提交值一致。
fn draft(viewer: &Viewer, data: &Value) -> Result<Value, ResourceError> {
    ResourceError::validate(&Validator::from_schema(OrderLines::form()), data, viewer)?;
    let quantity = quantity_of(data).ok_or_else(|| {
        failure(ResourceErrorKind::Invalid, "order-line-quantity-invalid").on_field("quantity")
    })?;
    Ok(json!({"item": cell_text(data.get("item")).trim(), "quantity": quantity}))
}

impl ResourceContract for OrderLines {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/orders/{order}/lines")
    }

    fn label() -> String {
        "Order line".to_owned()
    }

    fn plural_label() -> String {
        "Order lines".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "order-line-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "order-line-plural-label")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("item").label(MESSAGES.label("order-line-item")))
            .column(NumberColumn::make("quantity").label(MESSAGES.label("order-line-quantity")))
    }

    fn form() -> Schema {
        Schema::new()
            .component(
                TextInput::make("item")
                    .label(MESSAGES.label("order-line-item"))
                    .rule(Rule::required())
                    .rule(Rule::max_length(MAX_ITEM_CHARS))
                    .trim(),
            )
            .component(
                TextInput::make("quantity")
                    .label(MESSAGES.label("order-line-quantity"))
                    .helper_text(MESSAGES.label("order-line-quantity-hint"))
                    .rule(Rule::required())
                    .rule(Rule::integer())
                    .rule(Rule::between(1.0, MAX_QUANTITY as f64)),
            )
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("item").label(MESSAGES.label("order-line-item")))
            .entry(NumberEntry::make("quantity").label(MESSAGES.label("order-line-quantity")))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 订单在本租户里就谈得上它的明细，在不在回收站由 `HasMany` 在每次读写的同一条语句里核对：
    /// 先查后写的窗口里订单被删除时，写入以「上级记录不存在」失败，而不是写进回收站里的订单。
    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        let Some(scope) = store::scope(&self.orders.accounts, viewer).await? else {
            return Ok(ResourceAccess::none());
        };
        let row = self
            .orders
            .store
            .row(&scope, self.order)
            .await?
            .ok_or_else(super::not_found)?;
        if let Some(id) = id {
            self.read
                .find(viewer, self.order, *id)
                .await?
                .ok_or_else(not_found)?;
        }
        let read = ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View);
        Ok(if scope.admin || row.creator == scope.user {
            read.allow(ResourceOperation::Create)
                .allow(ResourceOperation::Update)
                .allow(ResourceOperation::Delete)
        } else {
            read
        })
    }

    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        self.read.records(viewer, self.order)
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let line = self.read.find(viewer, self.order, *id).await?;
        line.as_ref().map(record).ok_or_else(not_found)
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let draft = draft(viewer, data)?;
        Ok(self.write.create(viewer, self.order, &draft).await?.0)
    }

    async fn update(&self, viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        let draft = draft(viewer, data)?;
        Ok(self.write.update(viewer, self.order, *id, &draft).await?)
    }

    async fn delete(&self, viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        Ok(self.write.delete(viewer, self.order, *id).await?)
    }
}
