//! 租户内订单。租户只取自认证 session，URL 与表单里的任何字段都不参与租户判定；
//! 成员可建单、只能改删自己的单，admin 可改删本租户全部订单，跨租户的行对任何人都不存在。

mod form;
mod store;
#[cfg(test)]
mod tests;

use crate::db::Db;
use form::{amount_field, draft, reference_field, title_field};
use kxed::plugins::livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceFuture, ResourceOperation,
    ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, Dehydrator, Infolist, Record, RecordError, RecordPage, RecordSource,
    Schema, Table, TableQuery, TableState, TextColumn, TextEntry, Validator, Viewer,
};
use serde_json::{json, Value};
use std::sync::Arc;
use store::{failed, Scope};

#[derive(Clone)]
pub struct Orders {
    db: Db,
}

impl Orders {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    async fn scope(&self, viewer: &Viewer) -> Result<Scope, ResourceError> {
        store::scope(&self.db, viewer)
            .await?
            .ok_or_else(|| ResourceError::denied("Select a tenant you belong to"))
    }

    /// 条件写入没有命中时区分两种终局：本租户里有这行是无权，没有就是不存在。
    async fn refusal(&self, scope: &Scope, id: i64) -> ResourceError {
        match store::creator(&self.db, scope, id).await {
            Ok(Some(_)) => {
                ResourceError::denied("Only the creator or a tenant admin can change this order")
            }
            Ok(None) => ResourceError::not_found("Order not found"),
            Err(error) => failed(error),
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

/// 汇总只数本租户的行，门禁按这段文本断言每个租户看到的总数。
fn tenant_total(total: u64) -> Value {
    json!(format!("Orders in tenant: {total}"))
}

impl ResourceContract for Orders {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/orders")
    }

    fn label() -> String {
        "Order".to_owned()
    }

    fn plural_label() -> String {
        "Orders".to_owned()
    }

    fn record_label(record: &Value) -> String {
        cell_text(record.get("reference"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("reference").label("Reference"))
            .column(TextColumn::make("title").label("Title").summarize())
            .column(TextColumn::make("amount").label("Amount"))
            .column(TextColumn::make("owner").label("Created by"))
    }

    fn form() -> Schema {
        Schema::new()
            .component(reference_field())
            .component(title_field())
            .component(amount_field())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("reference").label("Reference"))
            .entry(TextEntry::make("title").label("Title"))
            .entry(TextEntry::make("amount").label("Amount"))
            .entry(TextEntry::make("owner").label("Created by"))
    }

    fn validator() -> Validator {
        Validator::new()
            .field(&reference_field())
            .field(&title_field())
            .field(&amount_field())
    }

    fn dehydrator() -> Dehydrator {
        Dehydrator::new()
            .field(&reference_field())
            .field(&title_field())
            .field(&amount_field())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> i64 {
        record.get("id").and_then(Value::as_i64).unwrap_or_default()
    }

    fn access<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: Option<&'a i64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async move {
            let Some(scope) = store::scope(&self.db, viewer).await? else {
                return Ok(ResourceAccess::none());
            };
            let Some(id) = id else {
                return Ok(ResourceAccess::none()
                    .allow(ResourceOperation::List)
                    .allow(ResourceOperation::Create));
            };
            match store::creator(&self.db, &scope, *id)
                .await
                .map_err(failed)?
            {
                Some(creator) => Ok(row_access(&scope, creator)),
                None => Err(ResourceError::not_found("Order not found")),
            }
        })
    }

    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
        let db = self.db.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let db = db.clone();
            let viewer = viewer.clone();
            async move {
                let scope = store::scope(&db, &viewer)
                    .await?
                    .ok_or_else(|| RecordError::denied("Select a tenant you belong to"))?;
                let (rows, total) = store::page(&db, &scope, query.offset(), query.per_page())
                    .await
                    .map_err(failed)?;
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

    fn find<'a>(&'a self, viewer: &'a Viewer, id: &'a i64) -> ResourceFuture<'a, Value> {
        Box::pin(async move {
            let scope = self.scope(viewer).await?;
            store::find(&self.db, &scope, *id)
                .await
                .map_err(failed)?
                .ok_or_else(|| ResourceError::not_found("Order not found"))
        })
    }

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, i64> {
        Box::pin(async move {
            let scope = self.scope(viewer).await?;
            let draft = draft(data)?;
            store::create(&self.db, &scope, &draft)
                .await
                .map_err(failed)?
        })
    }

    fn update<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a i64,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            let scope = self.scope(viewer).await?;
            let draft = draft(data)?;
            let changed = store::update(&self.db, &scope, *id, &draft.title, draft.amount)
                .await
                .map_err(failed)?;
            if changed == 1 {
                return Ok(());
            }
            Err(self.refusal(&scope, *id).await)
        })
    }

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a i64) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            let scope = self.scope(viewer).await?;
            if store::delete(&self.db, &scope, *id).await.map_err(failed)? == 1 {
                return Ok(());
            }
            Err(self.refusal(&scope, *id).await)
        })
    }
}
