//! 租户内订单。租户只取自认证 session，URL 与表单里的任何字段都不参与租户判定；
//! 成员可建单、只能改删自己的单，admin 可改删本租户全部订单，跨租户的行对任何人都不存在。

pub mod entity;
mod form;
mod store;
#[cfg(test)]
mod tests;

use crate::db::Db;
use crate::i18n::{label, message, text};
use form::{amount_field, draft, reference_field, title_field};
use kxed::plugins::livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, Infolist, Locale, Record, RecordError, RecordPage, Records, Schema,
    Table, TableQuery, TableState, TextColumn, TextEntry, Viewer,
};
use kxed::plugins::livecell::FlyAccounts;
use kxed::serde_json::{json, Value};
use std::sync::Arc;
use store::{Scope, Store};

fn failure(kind: ResourceErrorKind, key: &'static str) -> ResourceError {
    ResourceError::translated(kind, message(key))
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

    async fn scope(&self, viewer: &Viewer) -> Result<Scope, ResourceError> {
        store::scope(&self.accounts, viewer)
            .await?
            .ok_or_else(tenant_required)
    }

    /// 条件写入没有命中时区分两种终局：本租户里有这行是无权，没有就是不存在。
    async fn refusal(&self, scope: &Scope, id: i64, error: ResourceError) -> ResourceError {
        if !error.is_not_found() {
            return error;
        }
        match self.store.creator(scope, id).await {
            Ok(Some(_)) => failure(ResourceErrorKind::Denied, "order-creator-only"),
            Ok(None) => not_found(),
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
    } else {
        access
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

    fn localized_label(locale: &Locale) -> String {
        text(locale, "order-label")
    }

    fn localized_plural_label(locale: &Locale) -> String {
        text(locale, "order-plural-label")
    }

    fn record_label(record: &Value) -> String {
        cell_text(record.get("reference"))
    }

    fn table(state: &TableState) -> Table {
        let title = TextColumn::make("title")
            .label(label("order-title"))
            .summarize()
            .summary_label(label("order-tenant-total"));
        Table::make(state)
            .column(TextColumn::make("reference").label(label("order-reference")))
            .column(title)
            .column(TextColumn::make("amount").label(label("order-amount")))
            .column(TextColumn::make("owner").label(label("order-created-by")))
    }

    fn form() -> Schema {
        Schema::new()
            .component(reference_field())
            .component(title_field())
            .component(amount_field())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("reference").label(label("order-reference")))
            .entry(TextEntry::make("title").label(label("order-title")))
            .entry(TextEntry::make("amount").label(label("order-amount")))
            .entry(TextEntry::make("owner").label(label("order-created-by")))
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
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::Create));
        };
        match self.store.creator(&scope, *id).await? {
            Some(creator) => Ok(row_access(&scope, creator)),
            None => Err(not_found()),
        }
    }

    fn records(&self, viewer: &Viewer) -> Records {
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
                let more = query.offset() + (rows.len() as u64) < total;
                let records = rows
                    .into_iter()
                    .enumerate()
                    .map(|(index, row)| Record::keyed(row, "id", index));
                Ok::<_, RecordError>(
                    RecordPage::new(records)
                        .with_total(total)
                        .with_more(more)
                        .with_summaries([("title", tenant_total(total))]),
                )
            }
        })
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let scope = self.scope(viewer).await?;
        self.store.find(&scope, *id).await?.ok_or_else(not_found)
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let scope = self.scope(viewer).await?;
        let draft = draft(data)?;
        self.store.create(viewer, &scope, &draft).await
    }

    async fn update(&self, viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        let scope = self.scope(viewer).await?;
        let draft = draft(data)?;
        match self.store.update(viewer, *id, &draft).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.refusal(&scope, *id, error).await),
        }
    }

    async fn delete(&self, viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        let scope = self.scope(viewer).await?;
        match self.store.delete(viewer, *id).await {
            Ok(()) => Ok(()),
            Err(error) => Err(self.refusal(&scope, *id, error).await),
        }
    }
}
