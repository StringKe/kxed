//! 租户内订单。租户只取自认证 session，URL 与表单里的任何字段都不参与租户判定；
//! 成员可建单、只能改删自己的单，admin 可改删本租户全部订单，跨租户的行对任何人都不存在。
//! 删除的订单进回收站，能改删这行的人才能恢复它。数据方法都是 `procedures` 里的 procedure，记录级规则在 `OrderPolicy`。

mod binding;
pub mod board;
pub mod entity;
mod form;
pub mod lines;
mod procedures;
mod store;
#[cfg(test)]
mod tests;

use crate::db::Db;
use crate::i18n::MESSAGES;
use kxed::plugins::livecell::fly::{
    ActionScope, ExportAction, ImportAction, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceProcedures,
};
use kxed::plugins::livecell::sdui::{
    ClosureCtx, Color, FiltersLayout, IconColumn, Infolist, Link, NumberColumn, NumberEntry,
    PageLanguage, PreEscaped, ProcedureRecords, RecordError, RecordSource, Schema,
    SharedRecordSource, Table, TableQuery, TableState, TernaryFilter, TextColumn, TextEntry,
    Variant, Viewer, cell_text, current_procedures, escape_text_into, record_loader,
};
use kxed::plugins::livecell::{FlyAccounts, Text};
use kxed::serde_json::{Value, json};
use procedures::{
    create_order, delete_order, find_order, list_orders, restore_order, update_order,
};
use std::sync::Arc;
pub use store::Summary;
use store::{Scope, Store};

/// 金额按整元存储；列表的 `NumberColumn`、详情的 `NumberEntry` 与首页的 `Stat` 用同一个 `currency`：货币前缀、千分位与两位小数。
pub const CURRENCY: &str = "¥";

fn failure(kind: ResourceErrorKind, key: &'static str) -> ResourceError {
    ResourceError::translated(kind, MESSAGES.message(key))
}

fn not_found() -> ResourceError {
    failure(ResourceErrorKind::NotFound, "order-not-found")
}

fn tenant_required() -> ResourceError {
    failure(ResourceErrorKind::Denied, "order-tenant-required")
}

#[derive(Clone)]
pub struct Orders {
    store: Store,
    accounts: Arc<FlyAccounts>,
}

impl Orders {
    pub fn new(db: Db, accounts: Arc<FlyAccounts>) -> Result<Self, ResourceError> {
        Ok(Self {
            store: Store::new(db, accounts.clone())?,
            accounts,
        })
    }

    /// 首页仪表盘的读数，与列表同一个租户条件；不属于当前租户的 viewer 得到 `Denied`。
    pub async fn summary(&self, viewer: &Viewer) -> Result<Summary, ResourceError> {
        let scope = self.scope(viewer).await?;
        Ok(self.store.summary(&scope).await?)
    }

    async fn scope(&self, viewer: &Viewer) -> Result<Scope, ResourceError> {
        store::scope(&self.accounts, viewer)
            .await?
            .ok_or_else(tenant_required)
    }
}

/// 汇总只数本租户的行，`fly-cluster` 门禁按汇总标签后的数字断言每个租户看到的总数。
fn tenant_total(total: u64) -> Value {
    json!(total)
}

impl ResourceContract for Orders {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Order".to_owned()
    }

    fn plural_label() -> String {
        "Orders".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "order-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "order-plural-label")
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::icons::svg("receipt"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("reference"))
    }

    fn table(state: &TableState) -> Table {
        let title = TextColumn::make("title")
            .label(MESSAGES.label("order-title"))
            .summarize()
            .summary_label(MESSAGES.label("order-tenant-total"));
        Table::make(state)
            .searchable()
            .search_placeholder(MESSAGES.label("order-search-placeholder"))
            .filters_layout(FiltersLayout::Bar)
            .filter(
                TernaryFilter::make("shipped")
                    .label(MESSAGES.label("order-shipping"))
                    .labels(
                        MESSAGES.label("order-shipped"),
                        MESSAGES.label("order-awaiting"),
                    ),
            )
            .column(
                TextColumn::make("reference")
                    .label(MESSAGES.label("order-reference"))
                    .sortable()
                    .nowrap(),
            )
            .column(title)
            .column(
                NumberColumn::make("amount")
                    .label(MESSAGES.label("order-amount"))
                    .currency(CURRENCY)
                    .sortable(),
            )
            .column(
                IconColumn::make("shipped")
                    .label(MESSAGES.label("order-shipping"))
                    .boolean(
                        |ctx: &ClosureCtx<'_>| {
                            let mut out = String::new();
                            escape_text_into(&mut out, &MESSAGES.text(ctx, "order-shipped"));
                            PreEscaped(out)
                        },
                        |ctx: &ClosureCtx<'_>| {
                            let mut out = String::new();
                            escape_text_into(&mut out, &MESSAGES.text(ctx, "order-awaiting"));
                            PreEscaped(out)
                        },
                    ),
            )
            .column(TextColumn::make("owner").label(MESSAGES.label("order-created-by")))
    }

    fn row_links() -> Vec<Link> {
        vec![
            Link::make(
                MESSAGES.label("order-line-plural-label"),
                |ctx: &ClosureCtx<'_>| {
                    format!(
                        "/t/{}/orders/{}/lines",
                        cell_text(ctx.get("tenant")),
                        cell_text(ctx.get("id"))
                    )
                },
            )
            .visible(|ctx: &ClosureCtx<'_>| !cell_text(ctx.get("tenant")).is_empty()),
        ]
    }

    fn form() -> Schema {
        form::schema()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("reference").label(MESSAGES.label("order-reference")))
            .entry(TextEntry::make("title").label(MESSAGES.label("order-title")))
            .entry(
                NumberEntry::make("amount")
                    .label(MESSAGES.label("order-amount"))
                    .currency(CURRENCY),
            )
            .entry(TextEntry::make("owner").label(MESSAGES.label("order-created-by")))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 列表、回收站与顶栏搜索共用 `orders.list`，`access` 从槽位派生：能不能列、建、恢复看 procedure 的 `role`，每一行能不能看、改、删、恢复看 `OrderPolicy`。
    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .list(list_orders)
                .find(find_order)
                .create(create_order)
                .update(update_order)
                .delete(delete_order)
                .trash(list_orders, restore_order)
                .search(list_orders),
        )
    }

    /// 汇总行没有 JSON 形状，列表保留自己的数据源：数据仍来自 `orders.list`，总数再写进汇总行。
    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        let Some(procedures) = current_procedures() else {
            return record_loader(|_: TableQuery| async {
                Err(RecordError::new(
                    "orders are listed inside a Livecell page callback",
                ))
            });
        };
        let source = ProcedureRecords::new(procedures, list_orders);
        record_loader(move |query: TableQuery| {
            let source = source.clone();
            async move {
                let page = source.load(&query).await?;
                Ok::<_, RecordError>(match page.total() {
                    Some(total) => page.with_summaries([("title", tenant_total(total))]),
                    None => page,
                })
            }
        })
    }

    fn actions() -> Vec<ResourceAction> {
        let delete_selected = ResourceAction::new("delete_selected", ActionScope::Bulk)
            .run(board::cancel_orders)
            .configure(|action| {
                action
                    .label(MESSAGES.label("order-delete-selected"))
                    .variant(Variant::Filled)
                    .color(Color::Danger)
                    .requires_confirmation()
            })
            .success_notification(Text::msg("order-deleted-selected-notice"));
        vec![
            ExportAction::make().in_toolbar(),
            ImportAction::make(),
            delete_selected,
        ]
    }

    /// 业务租户的成员都能导出本租户的订单，也能逐行导入成自己创建的订单；导入的每一行仍经 `orders.create` 的同一组规则。
    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        let member = store::scope(&self.accounts, viewer).await?.is_some();
        Ok(member && id.is_none() && matches!(action, "export" | "import"))
    }
}
