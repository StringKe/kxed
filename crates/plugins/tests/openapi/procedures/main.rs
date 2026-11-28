//! 对外 procedure 投影成 `POST /_rpc/{name}`：与 `Router::api` 的路由同在一份文档，独立成一个测试 binary，因为 procedure 经 inventory 全局登记，会出现在同一 binary 的每份文档里。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::openapi::{utoipa, OpenApiPlugin, RouteDocs};
use kxed_runtime::procedure::{
    mutation, query, subscription, Id, ListInput, RpcEndpoint, Streamed, WithId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct CreateNote {
    #[garde(length(chars, min = 1, max = 80))]
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Note {
    pub id: u32,
    pub title: String,
    pub tag: Option<String>,
}

/// 写一条笔记。
#[mutation(name = "notes.create")]
async fn create_note(_ctx: &AppCtx, input: CreateNote) -> Result<Note, AppErr> {
    Ok(Note {
        id: 1,
        title: input.title,
        tag: None,
    })
}

#[query(name = "notes.count", public)]
async fn count_notes(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(0)
}

#[subscription(name = "notes.changes")]
async fn note_changes(_ctx: &AppCtx) -> Result<Streamed<Note>, AppErr> {
    Ok(Streamed::new(futures_util::stream::empty()))
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Retitle {
    #[garde(length(chars, min = 1, max = 80))]
    pub title: String,
}

#[query(name = "notes.get", public)]
async fn get_note(_ctx: &AppCtx, _input: Id<u64>) -> Result<Note, AppErr> {
    Err(AppErr::not_found())
}

#[mutation(name = "notes.retitle", public)]
async fn retitle_note(_ctx: &AppCtx, _input: WithId<u64, Retitle>) -> Result<(), AppErr> {
    Ok(())
}

#[query(name = "notes.search", public)]
async fn search_notes(_ctx: &AppCtx, _input: ListInput) -> Result<u32, AppErr> {
    Ok(0)
}

#[mutation(name = "notes.sweep", internal)]
async fn sweep_notes(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[query(name = "notes.rest_get", public, get = "/notes/{id}")]
async fn rest_get_note(_ctx: &AppCtx, _input: Id<u64>) -> Result<Note, AppErr> {
    Err(AppErr::not_found())
}

#[mutation(name = "notes.rest_retitle", public, patch = "/notes/{id}")]
async fn rest_retitle_note(_ctx: &AppCtx, _input: WithId<u64, Retitle>) -> Result<(), AppErr> {
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct NoteFilter {
    #[garde(skip)]
    pub page: u32,
    #[garde(skip)]
    pub q: Option<String>,
}

#[query(name = "notes.rest_list", public, get = "/notes")]
async fn rest_list_notes(_ctx: &AppCtx, _input: NoteFilter) -> Result<Vec<Note>, AppErr> {
    Ok(Vec::new())
}

#[mutation(name = "notes.rest_delete", delete = "/notes/{id}")]
async fn rest_delete_note(_ctx: &AppCtx, _input: Id<u64>) -> Result<(), AppErr> {
    Ok(())
}

#[utoipa::path(get, path = "/health", responses((status = 200, body = String)))]
async fn health() -> &'static str {
    "ok"
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 起 OpenApiPlugin 取 `/openapi.json`，同时收集启动期日志。
async fn served(rpc: bool) -> (Value, String) {
    let logs = Captured::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let mut docs = RouteDocs::default();
    let (schemas, paths, _): kxed_plugins::openapi::Routes = kxed_plugins::openapi::routes!(health);
    for (path, item) in paths.paths {
        docs.add(&path, item, schemas.clone());
    }
    let mut harness = PluginHarness::new().state(docs);
    if rpc {
        harness = harness.state(RpcEndpoint { api_version: 1 });
    }
    let mut running = harness
        .plugin(OpenApiPlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let response = running
        .http()
        .unwrap()
        .oneshot(Request::get("/openapi.json").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    running.shutdown().await.unwrap();
    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    (serde_json::from_slice(&body).unwrap(), logs)
}

#[tokio::test]
async fn every_public_procedure_is_a_post_path_beside_the_registered_routes() {
    let (document, _) = served(true).await;
    let paths = &document["paths"];
    assert!(paths["/health"]["get"].is_object(), "{paths}");
    assert!(
        paths["/_rpc/notes.sweep"].is_null(),
        "internal procedures stay out"
    );

    let create = &paths["/_rpc/notes.create"]["post"];
    assert_eq!(create["operationId"], "notes.create");
    assert_eq!(create["description"], "写一条笔记。");
    assert_eq!(
        create["requestBody"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/CreateNote" })
    );
    assert_eq!(
        create["responses"]["200"]["content"]["application/json"]["schema"],
        json!({ "$ref": "#/components/schemas/Note" })
    );
    for status in ["422", "default"] {
        assert_eq!(
            create["responses"][status]["content"]["application/json"]["schema"],
            json!({ "$ref": "#/components/schemas/AppErr" }),
            "{status}"
        );
    }
    assert_eq!(create["summary"], "notes.create");
    assert!(create["responses"]["401"].is_object());
    assert!(
        create["security"].is_null(),
        "no scheme declared, no requirement"
    );
    assert_eq!(document["servers"], json!([{ "url": "/" }]));

    let count = &paths["/_rpc/notes.count"]["post"];
    assert!(count["requestBody"].is_null(), "no input, no body: {count}");
    assert!(count["responses"]["422"].is_null());
    assert_eq!(count["security"], json!([]));

    let changes =
        &paths["/_rpc/notes.changes"]["post"]["responses"]["200"]["content"]["text/event-stream"];
    assert_eq!(
        changes["x-kxed-stream"],
        json!({ "$ref": "#/components/schemas/Note" })
    );

    let schemas = &document["components"]["schemas"];
    for name in ["CreateNote", "Note", "AppErr"] {
        assert!(schemas[name].is_object(), "{name}: {schemas}");
    }
    assert_eq!(
        schemas["Note"]["properties"]["tag"]["type"],
        json!(["string", "null"])
    );
}

#[tokio::test]
async fn id_with_id_and_list_input_project_their_wire_shapes() {
    let (document, _) = served(true).await;
    let body = |name: &str| {
        document["paths"][format!("/_rpc/{name}")]["post"]["requestBody"]["content"]
            ["application/json"]["schema"]
            .clone()
    };
    let get = body("notes.get");
    assert_eq!(get["required"], json!(["id"]), "{get}");
    assert_eq!(get["properties"]["id"]["type"], "integer");

    let retitle = body("notes.retitle");
    let parts = retitle["allOf"].as_array().expect("allOf");
    assert_eq!(parts.len(), 2, "{retitle}");
    assert_eq!(parts[0]["required"], json!(["id"]));
    let form = match parts[1]["$ref"].as_str() {
        Some(reference) => {
            document["components"]["schemas"][reference.rsplit('/').next().unwrap()].clone()
        }
        None => parts[1].clone(),
    };
    assert_eq!(form["properties"]["title"]["type"], "string", "{form}");

    assert_eq!(
        body("notes.search"),
        json!({ "$ref": "#/components/schemas/ListInput" })
    );
    let schemas = &document["components"]["schemas"];
    assert_eq!(
        schemas["ListInput"]["properties"]["filters"]["additionalProperties"],
        json!({ "$ref": "#/components/schemas/FilterValue" })
    );
    let variants = schemas["FilterValue"]["oneOf"]
        .as_array()
        .expect("an untagged enum is a oneOf");
    let kinds: Vec<&str> = variants
        .iter()
        .filter_map(|variant| variant["type"].as_str())
        .collect();
    assert_eq!(kinds, ["boolean", "number", "string", "array"]);
    assert_eq!(variants[3]["items"]["type"], "string");
    for name in ["SortKey", "SortDirection"] {
        assert!(schemas[name].is_object(), "{name}: {schemas}");
    }
}

#[tokio::test]
async fn without_rpc_plugin_the_document_is_still_served_and_a_warning_names_the_gap() {
    let (document, logs) = served(false).await;
    assert!(document["paths"]["/_rpc/notes.create"]["post"].is_object());
    assert!(logs.contains("ProcedurePlugin is not active"), "{logs}");
    let (_, logs) = served(true).await;
    assert!(!logs.contains("ProcedurePlugin is not active"), "{logs}");
}

#[tokio::test]
async fn rest_routes_project_path_and_query_parameters_and_strip_path_keys_from_body() {
    let (document, _) = served(true).await;
    let paths = &document["paths"];

    let get_op = &paths["/notes/{id}"]["get"];
    assert_eq!(get_op["operationId"], "notes.rest_get.http");
    assert!(get_op["requestBody"].is_null(), "{get_op}");
    assert_eq!(get_op["parameters"][0]["name"], "id");
    assert_eq!(get_op["parameters"][0]["in"], "path");
    assert_eq!(get_op["parameters"][0]["required"], true);

    let patch_op = &paths["/notes/{id}"]["patch"];
    assert_eq!(patch_op["parameters"][0]["name"], "id");
    assert_eq!(patch_op["parameters"][0]["in"], "path");
    let patch_body = &patch_op["requestBody"]["content"]["application/json"]["schema"];
    assert!(
        patch_body["properties"]["id"].is_null(),
        "path parameter `id` must be stripped from requestBody: {patch_body}"
    );
    assert_eq!(patch_body["properties"]["title"]["type"], "string");

    let delete_op = &paths["/notes/{id}"]["delete"];
    assert_eq!(delete_op["parameters"][0]["name"], "id");
    assert!(delete_op["requestBody"].is_null(), "{delete_op}");

    let list_op = &paths["/notes"]["get"];
    assert!(list_op["requestBody"].is_null(), "{list_op}");
    let params = list_op["parameters"].as_array().expect("query parameters");
    let query_names: Vec<&str> = params
        .iter()
        .filter(|param| param["in"] == "query")
        .filter_map(|param| param["name"].as_str())
        .collect();
    assert!(
        query_names.contains(&"page") && query_names.contains(&"q"),
        "{params:?}"
    );
    assert!(
        params
            .iter()
            .any(|param| param["in"] == "header" && param["name"] == "X-Kxed-Api"),
        "{params:?}"
    );
    assert!(
        patch_op["parameters"]
            .as_array()
            .expect("patch parameters")
            .iter()
            .any(|param| param["in"] == "header" && param["name"] == "Idempotency-Key"),
        "{patch_op}"
    );
}
