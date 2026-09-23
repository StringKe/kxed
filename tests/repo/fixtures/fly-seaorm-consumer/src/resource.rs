use crate::model;
use kxed_livecell_fly::sdui::{
    Dehydrator, Infolist, Modal, RecordSource, Rule, Schema, Table, TableQuery, TableState,
    TextColumn, TextEntry, TextInput, Validator, Viewer,
};
use kxed_livecell_fly::seaorm::{RecordKey, SeaOrmStore, record_key};
use kxed_livecell_fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceFuture, ResourceRoutes,
};
use serde_json::{Value, json};
use std::sync::Arc;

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

    fn access<'a>(
        &'a self,
        viewer: &'a Viewer,
        _id: Option<&'a Self::Id>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async move {
            if viewer.is_authenticated() && viewer.tenant().is_some() {
                Ok(ResourceAccess::all())
            } else {
                Err(ResourceError::denied("Member required"))
            }
        })
    }

    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
        self.0.records(viewer)
    }

    fn find<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a Self::Id,
    ) -> ResourceFuture<'a, Self::Record> {
        Box::pin(async move { self.0.find(viewer, id.0).await.map_err(Into::into) })
    }

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, Self::Id> {
        Box::pin(async move { self.0.create(viewer, data).await.map_err(Into::into) })
    }

    fn update<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a Self::Id,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move { self.0.update(viewer, id.0, data).await.map_err(Into::into) })
    }

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a Self::Id) -> ResourceFuture<'a, ()> {
        Box::pin(async move { self.0.delete(viewer, id.0).await.map_err(Into::into) })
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

    fn authorize_action<'a>(
        &'a self,
        viewer: &'a Viewer,
        action: &'a str,
        id: Option<&'a Self::Id>,
    ) -> ResourceFuture<'a, bool> {
        Box::pin(async move {
            let Some(id) = id.filter(|_| action == "rename" && viewer.is_authenticated()) else {
                return Ok(false);
            };
            self.0
                .find(viewer, id.0)
                .await
                .map(|_| true)
                .map_err(Into::into)
        })
    }

    fn run_action<'a>(
        &'a self,
        viewer: &'a Viewer,
        action: &'a str,
        target: &'a ActionTarget<Self::Id>,
        data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            let ("rename", ActionTarget::Record(id)) = (action, target) else {
                return Err(ResourceError::denied("Action denied"));
            };
            self.0.update(viewer, id.0, data).await.map_err(Into::into)
        })
    }
}
