use crate::{model, resource::Notes};
use kxed_livecell_fly::sdui::{
    modal_field, ClientKind, ClientMessage, ComponentCall, ComponentUpdate, LivecellRuntime,
    Viewer, PROTOCOL_VERSION,
};
use kxed_livecell_fly::seaorm::SeaOrmStore;
use kxed_livecell_fly::{ActionScope, EditPage, ResourceAction, ResourceContract};
use serde_json::json;

pub async fn verify(store: &SeaOrmStore<model::Entity>, viewer: &Viewer) {
    let id = store
        .create(viewer, &json!({"title": "Before action"}))
        .await
        .unwrap();
    let foreign = Viewer::authenticated("member").with_tenant("foreign");
    let other = store
        .create(&foreign, &json!({"title": "Foreign note"}))
        .await
        .unwrap();
    let notes = Notes(store.clone());
    let runtime = LivecellRuntime::default();
    runtime
        .page("/notes/{id}/edit", move || EditPage::make(notes.clone()))
        .unwrap();
    let mounted = runtime
        .mount(&Notes::routes().edit(&id.to_string()), None, viewer.clone())
        .await
        .unwrap();
    let action = ResourceAction::new("rename", ActionScope::Record);
    let mut request = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection,
        page: mounted.page,
        guard: None,
        csrf: mounted.csrf,
        revision: mounted.revision,
        event_id: "forged-action".into(),
        kind: ClientKind::Event,
        target: "$batch".into(),
        payload: json!({}),
        updates: vec![
            ComponentUpdate {
                path: format!(
                    "field:{}",
                    modal_field(&action.key(Some(&id.to_string())), "title")
                ),
                value: json!("  After action  "),
            },
            ComponentUpdate {
                path: format!(
                    "field:{}",
                    modal_field(&action.key(Some(&id.to_string())), "tenant")
                ),
                value: json!("foreign"),
            },
        ],
        calls: vec![ComponentCall {
            method: action.method(),
            params: vec![json!(other.to_string())],
            metadata: json!({"tenant": "foreign"}),
        }],
    };
    let rejected = runtime.handle(request.clone(), viewer).await.unwrap();
    assert!(rejected.error.is_none());
    assert_eq!(
        store.find(&foreign, other.0).await.unwrap().unwrap().title,
        "Foreign note"
    );
    request.revision = rejected.revision;
    request.event_id = "accepted-action".into();
    request.calls[0].params = vec![json!(id.to_string())];
    let saved = runtime.handle(request, viewer).await.unwrap();
    assert!(saved.error.is_none());
    let saved = store.find(viewer, id.0).await.unwrap().unwrap();
    assert_eq!(saved.title, "After action");
    assert_eq!(saved.tenant, viewer.tenant().unwrap());
    store.delete(viewer, id.0).await.unwrap();
    store.delete(&foreign, other.0).await.unwrap();
}
