mod actions;
mod audit;
mod model;
mod pagination;
mod procedures;
mod relation_pages;
mod relations;
mod resource;
mod tag_links;
mod tags;

use kxed_livecell::fly::sdui::{LivecellRuntime, Viewer};
use kxed_livecell::fly::seaorm::{
    sea_orm::{ConnectionTrait, Database, Schema},
    ColumnRule, DataScope, SeaOrmStore,
};
use kxed_livecell::fly::{EditPage, ListPage, ResourceContract, ResourceError, ACTION_SAVE};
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
    procedures::install(&runtime, &store);
    let list = resource.clone();
    runtime
        .page("/notes", move || ListPage::make(list.clone()))
        .unwrap();
    runtime
        .page("/notes/{id}/edit", move || EditPage::make(resource.clone()))
        .unwrap();
    let mut edit = runtime
        .test(
            &resource::Notes::routes().edit(&id.to_string()),
            alpha.clone(),
        )
        .await
        .unwrap();
    let response = edit
        .set("field:title", "Updated")
        .set("field:tenant", "beta")
        .submit(ACTION_SAVE)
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
