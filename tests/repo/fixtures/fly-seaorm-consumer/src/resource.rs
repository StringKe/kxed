use crate::model;
use crate::procedures::RENAME;
use kxed_livecell::fly::sdui::{
    Infolist, Modal, Schema, SharedRecordSource, Table, TableQuery, TableState, TextColumn,
    TextEntry, TextInput, Viewer,
};
use kxed_livecell::fly::seaorm::{record_key, RecordKey, SeaOrmStore};
use kxed_livecell::fly::{
    ActionScope, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceRoutes,
};
use serde_json::{json, Value};

#[derive(Clone)]
pub struct Notes(pub SeaOrmStore<model::Entity>);

impl ResourceContract for Notes {
    type Record = model::Model;
    type Id = RecordKey<i64>;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/notes")
    }
    fn label() -> String {
        "Note".to_string()
    }
    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title"))
    }
    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination().with_per_page(1)
    }
    fn form() -> Schema {
        Schema::new().component(TextInput::make("title").live())
    }
    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("title"))
    }
    fn record_value(record: &Self::Record) -> Value {
        json!({"id":record.id, "title":record.title})
    }
    fn record_id(record: &Self::Record) -> Self::Id {
        record_key::<model::Entity>(record)
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        if viewer.is_authenticated() && viewer.tenant().is_some() {
            Ok(ResourceAccess::all())
        } else {
            Err(ResourceError::denied("Member required"))
        }
    }

    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        self.0.records(viewer)
    }

    async fn find(&self, viewer: &Viewer, id: &Self::Id) -> Result<Self::Record, ResourceError> {
        self.0
            .find(viewer, id.0)
            .await?
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        Ok(self.0.create(viewer, data).await?)
    }

    async fn update(
        &self,
        viewer: &Viewer,
        id: &Self::Id,
        data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(self.0.update(viewer, id.0, data).await?)
    }

    async fn delete(&self, viewer: &Viewer, id: &Self::Id) -> Result<(), ResourceError> {
        Ok(self.0.delete(viewer, id.0).await?)
    }

    fn actions() -> Vec<ResourceAction> {
        vec![rename()]
    }
}

/// 放行、校验与写入都由 `RENAME` procedure 负责，资源不再实现 `authorize_action` 与 `run_action`。
pub fn rename() -> ResourceAction {
    let field = TextInput::make("title").trim().live();
    ResourceAction::new("rename", ActionScope::Record)
        .run(RENAME)
        .configure(|action| {
            action
                .label("Rename")
                .modal(Modal::make("Rename").schema([field]))
        })
}
