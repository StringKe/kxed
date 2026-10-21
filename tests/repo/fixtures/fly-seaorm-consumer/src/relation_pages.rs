use crate::{model, relations};
use kxed_livecell_fly::sdui::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Infolist, LivecellRuntime,
    Schema, SharedRecordSource, Table, TableQuery, TableState, TextColumn, TextEntry, TextInput, Viewer,
    PROTOCOL_VERSION,
};
use kxed_livecell_fly::seaorm::{record_key, HasMany, RecordKey, SeaOrmStore};
use kxed_livecell_fly::{
    RelationPages, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceRoutes, ACTION_SAVE,
};
use serde_json::{json, Value};

fn not_found() -> ResourceError {
    ResourceError::operation(ResourceErrorKind::NotFound)
}

struct Comments {
    parents: SeaOrmStore<model::Entity>,
    relation: HasMany<model::Entity, relations::Entity>,
    owner: RecordKey<i64>,
}

impl ResourceContract for Comments {
    type Record = relations::Model;
    type Id = RecordKey<i64>;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/notes/{note}/comments")
    }
    fn label() -> String {
        "Comment".into()
    }
    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("text"))
    }
    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination().with_per_page(1)
    }
    fn form() -> Schema {
        Schema::new().component(TextInput::make("text").live())
    }
    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("text"))
    }
    fn record_value(record: &Self::Record) -> Value {
        json!({"id":record.id, "text":record.text})
    }
    fn record_id(record: &Self::Record) -> Self::Id {
        record_key::<relations::Entity>(record)
    }

    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        if !viewer.is_authenticated() || viewer.tenant().is_none() {
            return Err(ResourceError::denied("Member required"));
        }
        self.parents.find(viewer, self.owner.0).await?.ok_or_else(not_found)?;
        if let Some(id) = id {
            self.relation.find(viewer, self.owner.0, id.0).await?.ok_or_else(not_found)?;
        }
        Ok(ResourceAccess::all())
    }
    fn records(&self, viewer: &Viewer) -> SharedRecordSource {
        self.relation.records(viewer, self.owner.0)
    }
    async fn find(&self, viewer: &Viewer, id: &Self::Id) -> Result<Self::Record, ResourceError> {
        self.relation.find(viewer, self.owner.0, id.0).await?.ok_or_else(not_found)
    }
    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        Ok(self.relation.create(viewer, self.owner.0, data).await?)
    }
    async fn update(&self, viewer: &Viewer, id: &Self::Id, data: &Value) -> Result<(), ResourceError> {
        Ok(self.relation.update(viewer, self.owner.0, id.0, data).await?)
    }
    async fn delete(&self, viewer: &Viewer, id: &Self::Id) -> Result<(), ResourceError> {
        Ok(self.relation.delete(viewer, self.owner.0, id.0).await?)
    }
}

pub async fn verify(
    relation: HasMany<model::Entity, relations::Entity>,
    parents: SeaOrmStore<model::Entity>,
    owner: i64,
    comment: i64,
) {
    let runtime = LivecellRuntime::default();
    let source = relation.clone();
    RelationPages::new(Comments::routes(), "note", move |owner: RecordKey<i64>| {
        Comments {
            parents: parents.clone(),
            relation: source.clone(),
            owner,
        }
    })
    .register(&runtime)
    .unwrap();
    let viewer = Viewer::authenticated("member").with_tenant("alpha");
    let base = format!("/notes/{owner}/comments");
    let listed = runtime.mount(&base, None, viewer.clone()).await.unwrap();
    assert!(listed
        .html
        .to_string()
        .contains(&format!("{base}/{comment}/edit")));
    assert!(listed.html.to_string().contains("Related"));
    let next = relation
        .create(&viewer, owner, &json!({"text":"Next comment"}))
        .await
        .unwrap();
    crate::pagination::verify(
        &runtime,
        &base,
        &viewer,
        relation.records(&viewer, owner),
        Comments::table_defaults(),
        ["Related", "Next comment"],
    )
    .await;
    relation.delete(&viewer, owner, next.0).await.unwrap();
    let edit = runtime
        .mount(&format!("{base}/{comment}/edit"), None, viewer.clone())
        .await
        .unwrap();
    let response = runtime
        .handle(
            ClientMessage {
                version: PROTOCOL_VERSION,
                connection: edit.connection.clone(),
                page: edit.page.clone(),
                guard: None,
                csrf: edit.csrf.clone(),
                revision: edit.revision,
                event_id: "save-related".into(),
                kind: ClientKind::Event,
                target: "$batch".into(),
                payload: json!({}),
                updates: vec![
                    ComponentUpdate {
                        path: "field:text".into(),
                        value: json!("Saved through relation page"),
                    },
                    ComponentUpdate {
                        path: "field:note_id".into(),
                        value: json!(999),
                    },
                ],
                calls: vec![ComponentCall {
                    method: ACTION_SAVE.into(),
                    params: vec![],
                    metadata: json!({}),
                }],
            },
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(response.error, None);
    let stored = relation.find(&viewer, owner, comment).await.unwrap().unwrap();
    assert_eq!(stored.text, "Saved through relation page");
    assert_eq!(stored.note_id, Some(owner));
    let foreign = runtime
        .mount(
            &base,
            None,
            Viewer::authenticated("member").with_tenant("beta"),
        )
        .await
        .unwrap();
    assert!(!foreign
        .html
        .to_string()
        .contains("Saved through relation page"));
}
