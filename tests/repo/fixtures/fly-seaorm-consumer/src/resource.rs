use crate::model;
use kxed_livecell_fly::sdui::{
    Dehydrator, Infolist, Modal, Rule, Schema, SharedRecordSource, Table, TableQuery, TableState,
    TextColumn, TextEntry, TextInput, Validator, Viewer,
};
use kxed_livecell_fly::seaorm::{RecordKey, SeaOrmStore, record_key};
use kxed_livecell_fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceRoutes,
};
use serde_json::{Value, json};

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

    async fn update(&self, viewer: &Viewer, id: &Self::Id, data: &Value) -> Result<(), ResourceError> {
        Ok(self.0.update(viewer, id.0, data).await?)
    }

    async fn delete(&self, viewer: &Viewer, id: &Self::Id) -> Result<(), ResourceError> {
        Ok(self.0.delete(viewer, id.0).await?)
    }

    fn actions() -> Vec<ResourceAction> {
        let field = TextInput::make("title")
            .rule(Rule::required())
            .trim()
            .live();
        vec![
            ResourceAction::new("rename", ActionScope::Record)
                .validator(Validator::new().field(&field))
                .dehydrator(Dehydrator::new().field(&field))
                .configure(|action| {
                    action
                        .label("Rename")
                        .modal(Modal::make("Rename").schema([field]))
                }),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&Self::Id>,
    ) -> Result<bool, ResourceError> {
        let Some(id) = id.filter(|_| action == "rename" && viewer.is_authenticated()) else {
            return Ok(false);
        };
        self.0
            .find(viewer, id.0)
            .await?
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        Ok(true)
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<Self::Id>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let ("rename", ActionTarget::Record(id)) = (action, target) else {
            return Err(ResourceError::denied("Action denied"));
        };
        Ok(self.0.update(viewer, id.0, data).await?)
    }
}
