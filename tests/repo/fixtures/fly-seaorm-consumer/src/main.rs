mod actions;
mod audit;
mod model;
mod pagination;
mod relation_pages;
mod relations;
mod resource;
mod tag_links;
mod tags;

use kxed_livecell_fly::sdui::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, LivecellRuntime, PROTOCOL_VERSION,
    Viewer,
};
use kxed_livecell_fly::seaorm::{
    ColumnRule, DataScope, SeaOrmStore,
    sea_orm::{ConnectionTrait, Database, Schema},
};
use kxed_livecell_fly::{ACTION_SAVE, EditPage, ListPage, ResourceContract, ResourceError};
use serde_json::json;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute(&Schema::new(db.get_database_backend()).create_table_from_entity(model::Entity))
        .await
        .unwrap();
    let store = SeaOrmStore::<model::Entity>::new(
        db.clone(),
        [ColumnRule::new(model::Column::Title).writable()],
        |viewer| async move {
            let tenant = viewer
                .tenant()
                .ok_or_else(|| ResourceError::denied("Tenant required"))?;
            Ok(DataScope::tenant(model::Column::Tenant, tenant))
        },
        resource::Notes::record_value,
    )
    .unwrap();
    let alpha = Viewer::authenticated("member").with_tenant("alpha");
    let beta = Viewer::authenticated("member").with_tenant("beta");
    let id = store
        .create(&alpha, &json!({"title":"Original", "tenant":"beta"}))
        .await
        .unwrap();
    let resource = resource::Notes(store.clone());
    let runtime = LivecellRuntime::default();
    let list = resource.clone();
    runtime
        .page("/notes", move || ListPage::make(list.clone()))
        .unwrap();
    runtime
        .page("/notes/{id}/edit", move || EditPage::make(resource.clone()))
        .unwrap();
    let mounted = runtime
        .mount(
            &resource::Notes::routes().edit(&id.to_string()),
            None,
            alpha.clone(),
        )
        .await
        .unwrap();
    let response = runtime
        .handle(
            ClientMessage {
                version: PROTOCOL_VERSION,
                connection: mounted.connection.clone(),
                page: mounted.page.clone(),
                guard: None,
                csrf: mounted.csrf.clone(),
                revision: mounted.revision,
                event_id: "save".to_string(),
                kind: ClientKind::Event,
                target: "$batch".to_string(),
                payload: json!({}),
                updates: vec![
                    ComponentUpdate {
                        path: "field:title".to_string(),
                        value: json!("Updated"),
                    },
                    ComponentUpdate {
                        path: "field:tenant".to_string(),
                        value: json!("beta"),
                    },
                ],
                calls: vec![ComponentCall {
                    method: ACTION_SAVE.to_string(),
                    params: vec![],
                    metadata: json!({}),
                }],
            },
            &alpha,
        )
        .await
        .unwrap();
    assert_eq!(response.error, None);
    let record = store.find(&alpha, id.0).await.unwrap().unwrap();
    assert_eq!(record.title, "Updated");
    assert_eq!(record.tenant, "alpha");
    assert!(store.find(&beta, id.0).await.ok().flatten().is_none());
    let listed = runtime.mount("/notes", None, alpha.clone()).await.unwrap();
    assert!(listed.html.to_string().contains("Updated"));
    let foreign = runtime.mount("/notes", None, beta).await.unwrap();
    assert!(!foreign.html.to_string().contains("Updated"));
    store
        .create(&alpha, &json!({"title":"Next note"}))
        .await
        .unwrap();
    pagination::verify(
        &runtime,
        "/notes",
        &alpha,
        store.records(&alpha),
        resource::Notes::table_defaults(),
        ["Updated", "Next note"],
    )
    .await;
    relations::verify(&db, &store, id.0).await;
    tag_links::verify(&db, &store, id.0).await;
    actions::verify(&store, &alpha).await;
    audit::verify(&db).await;
    db.close().await.unwrap();
    println!("PASS: packaged Fly SeaORM CRUD and relations enforced scopes and audit columns");
}
