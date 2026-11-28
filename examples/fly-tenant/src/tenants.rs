//! 运维 Panel 的根路径 `/`：全部租户的只读目录，只对运维租户 ops 里的 `operator` 开放。
//! 列表就在根路径，没有上一级：业务租户的账户打开 `/` 得到 403，结果页的出口是 Panel 从账户路由填入的账户页。

use crate::db::Db;
use crate::i18n::MESSAGES;
use crate::roles::OPERATOR;
use crate::seed::OPERATIONS;
use kxed::plugins::livecell::fly::seaorm::account::tables::tenant;
use kxed::plugins::livecell::fly::{
    into_resource_error, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceOperation, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    record_loader, PageLanguage, Record, RecordError, RecordPage, Schema, SharedRecordSource,
    Table, TableQuery, TableState, TextColumn, TextInput, Viewer,
};
use kxed::plugins::livecell::FlyAccounts;
use kxed::plugins::seaorm::sea_orm::{EntityTrait, PaginatorTrait, QueryOrder, QuerySelect};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
pub struct Tenants {
    db: Db,
    accounts: Arc<FlyAccounts>,
}

impl Tenants {
    pub fn new(db: Db, accounts: Arc<FlyAccounts>) -> Self {
        Self { db, accounts }
    }

    /// 角色每次从成员表重读：只有当前租户是 ops 且角色是 `operator` 的账户看得到目录。
    async fn operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        let role = self
            .accounts
            .member_role_of(viewer)
            .await
            .map_err(into_resource_error)?;
        Ok(viewer.tenant() == Some(OPERATIONS) && role.as_deref() == Some(OPERATOR))
    }
}

fn record(model: tenant::Model) -> Value {
    json!({"id": model.id, "name": model.name})
}

impl ResourceContract for Tenants {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/")
    }

    fn label() -> String {
        "Tenant".to_owned()
    }

    fn plural_label() -> String {
        "Tenants".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "tenant-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "tenant-plural-label")
    }

    fn icon() -> Option<kxed::plugins::livecell::sdui::Html> {
        Some(crate::icons::svg("building"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(
                TextColumn::make("id")
                    .label(MESSAGES.label("tenant-id"))
                    .nowrap(),
            )
            .column(TextColumn::make("name").label(MESSAGES.label("tenant-name")))
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label(MESSAGES.label("tenant-name")))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.operator(viewer).await? {
            Ok(ResourceAccess::none().allow(ResourceOperation::List))
        } else {
            Ok(ResourceAccess::none())
        }
    }

    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        let tenants = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let tenants = tenants.clone();
            let viewer = viewer.clone();
            async move {
                if !tenants.operator(&viewer).await? {
                    return Err(RecordError::from(ResourceError::operation(
                        ResourceErrorKind::Denied,
                    )));
                }
                let rows = tenant::Entity::find().order_by_asc(tenant::Column::Id);
                let total = rows
                    .clone()
                    .count(&tenants.db)
                    .await
                    .map_err(ResourceError::from)?;
                let models = rows
                    .offset(query.offset())
                    .limit(u64::from(query.per_page()))
                    .all(&tenants.db)
                    .await
                    .map_err(ResourceError::from)?;
                let more = query.offset() + (models.len() as u64) < total;
                let records = models
                    .into_iter()
                    .enumerate()
                    .map(|(index, model)| Record::keyed(record(model), "id", index));
                Ok::<_, RecordError>(RecordPage::new(records).with_total(total).with_more(more))
            }
        })
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        tenant::Entity::find_by_id(id.clone())
            .one(&self.db)
            .await?
            .map(record)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }
}
