//! 租户内订单。租户只取自认证 session，URL 与表单里的任何字段都不参与租户判定；
//! 成员可建单、只能改删自己的单，admin 可改删本租户全部订单，跨租户的行对任何人都不存在。
//! 删除的订单进回收站，能改删这行的人才能恢复它。

pub mod entity;
mod form;
pub mod lines;
mod store;
#[cfg(test)]
mod tests;

use crate::db::Db;
use crate::i18n::MESSAGES;
use form::draft;
use kxed::plugins::livecell::fly::{
    ExportAction, ImportAction, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, Infolist, NumberColumn, NumberEntry, PageLanguage, Record,
    RecordError, RecordPage, Schema, SearchQuery, SharedRecordSource, Table, TableQuery,
    TableState, TextColumn, TextEntry, Viewer,
};
use kxed::plugins::livecell::FlyAccounts;
use kxed::serde_json::{json, Value};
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

    /// 条件写入没有命中时区分两种终局：本租户里有这行且它处在写入要求的状态（`deleted`：在回收站里）是无权，否则就是不存在。
    async fn refusal(
        &self,
        scope: &Scope,
        id: i64,
        deleted: bool,
        error: ResourceError,
    ) -> ResourceError {
        if !error.is_not_found() {
            return error;
        }
        match self.store.row(scope, id).await {
            Ok(Some(row)) if row.deleted == deleted => {
                failure(ResourceErrorKind::Denied, "order-creator-only")
            }
            Ok(_) => not_found(),
            Err(error) => error.into(),
        }
    }
}

fn row_access(scope: &Scope, creator: i64) -> ResourceAccess {
    let access = ResourceAccess::none().allow(ResourceOperation::View);
    if scope.admin || creator == scope.user {
        access
            .allow(ResourceOperation::Update)
            .allow(ResourceOperation::Delete)
            .allow(ResourceOperation::Restore)
    } else {
        access
    }
}

/// 汇总只数本租户的行，`fly-cluster` 门禁按汇总标签后的数字断言每个租户看到的总数。
fn tenant_total(total: u64) -> Value {
    json!(total)
}

fn record_page(query: &TableQuery, rows: Vec<Value>, total: u64) -> RecordPage {
    let more = query.offset() + (rows.len() as u64) < total;
    let records = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| Record::keyed(row, "id", index));
    RecordPage::new(records).with_total(total).with_more(more)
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

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("reference"))
    }

    fn table(state: &TableState) -> Table {
        let title = TextColumn::make("title")
            .label(MESSAGES.label("order-title"))
            .summarize()
            .summary_label(MESSAGES.label("order-tenant-total"));
        Table::make(state)
            .column(
                TextColumn::make("reference")
                    .label(MESSAGES.label("order-reference"))
                    .nowrap(),
            )
            .column(title)
            .column(
                NumberColumn::make("amount")
                    .label(MESSAGES.label("order-amount"))
                    .currency(CURRENCY),
            )
            .column(TextColumn::make("owner").label(MESSAGES.label("order-created-by")))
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

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        let Some(scope) = store::scope(&self.accounts, viewer).await? else {
            return Ok(ResourceAccess::none());
        };
        let Some(id) = id else {
            // 成员与 admin 都能进回收站，能恢复哪一行按行级判定。
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::Create)
                .allow(ResourceOperation::Restore));
        };
        // 订单 ID 由自增主键从 1 起分配：0 与负数不是写错了哪张单，而是链接本身无效，结果页说「请求无效」而不是「不存在」。
        if *id < 1 {
            return Err(failure(ResourceErrorKind::Invalid, "order-id-invalid"));
        }
        match self.store.row(&scope, *id).await? {
            Some(row) => Ok(row_access(&scope, row.creator)),
            None => Err(not_found()),
        }
    }

    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        let orders = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let Orders { store, accounts } = orders.clone();
            let viewer = viewer.clone();
            async move {
                let scope = store::scope(&accounts, &viewer)
                    .await?
                    .ok_or_else(|| RecordError::from(tenant_required()))?;
                let (rows, total) = store.page(&scope, query.offset(), query.per_page()).await?;
                Ok::<_, RecordError>(
                    record_page(&query, rows, total)
                        .with_summaries([("title", tenant_total(total))]),
                )
            }
        })
    }

    async fn list_deleted(
        &self,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let scope = self.scope(viewer).await?;
        let (rows, total) = self
            .store
            .deleted_page(&scope, query.offset(), query.per_page())
            .await?;
        Ok(record_page(query, rows, total))
    }

    async fn restore(&self, viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        let scope = self.scope(viewer).await?;
        match self.store.restore(viewer, *id).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.refusal(&scope, *id, true, error).await),
        }
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let scope = self.scope(viewer).await?;
        self.store.find(&scope, *id).await?.ok_or_else(not_found)
    }

    /// 顶栏搜索按引用号与标题匹配本租户的单；不属于当前租户的 viewer 没有结果，Panel 也不会给他这一组。
    async fn global_search(
        &self,
        viewer: &Viewer,
        query: &SearchQuery,
    ) -> Result<Option<Vec<Value>>, ResourceError> {
        let Some(scope) = store::scope(&self.accounts, viewer).await? else {
            return Ok(Some(Vec::new()));
        };
        let limit = u32::try_from(query.limit()).unwrap_or(u32::MAX);
        Ok(Some(self.store.search(&scope, query.term(), limit).await?))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let scope = self.scope(viewer).await?;
        let draft = draft(viewer, data)?;
        self.store.create(viewer, &scope, &draft).await
    }

    async fn update(&self, viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        let scope = self.scope(viewer).await?;
        let draft = draft(viewer, data)?;
        match self.store.update(viewer, *id, &draft).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.refusal(&scope, *id, false, error).await),
        }
    }

    async fn delete(&self, viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        let scope = self.scope(viewer).await?;
        match self.store.delete(viewer, *id).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.refusal(&scope, *id, false, error).await),
        }
    }

    fn actions() -> Vec<ResourceAction> {
        vec![ExportAction::make(), ImportAction::make()]
    }

    /// 业务租户的成员都能导出本租户的订单，也能逐行导入成自己创建的订单；导入的每一行仍经 `create` 的同一组规则。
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
